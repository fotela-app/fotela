//! What a backup consists of, and pushing it. Paths of the data directory do
//! not leave this module.
//!
//! A backup is two parts. *Files* are what never changes in place while a
//! server runs: sidecars, the originals they name, sealed journal segments;
//! they are listed and read where they are. The *cut* is everything else,
//! copied aside in one go by [`Stores::take_cut`], which must run where nothing
//! is being written (the writer thread, or under the exclusive lock). Sidecars
//! are listed after the cut: an asset imported in between is simply included.
//! Nothing may be purged until the push has ended.

use super::restic::{Progress, Push, Pushed, Repo, ToolError};
use crate::fsutil::{atomic_write_private, io_err, unique_name};
use crate::s3::Access;
use crate::{
    BlobStat, BlobStore, DocScope, Durability, Fence, Keys, MetaStore, ORIGINALS_KEY, Result, SealedStore, StoreError, Stores,
};
use fotela_protocol::{BlobEntry, ContentHash, LibraryDoc, LibraryId, Locator, Sidecar, SidecarFile};
use fotela_seal::sealed_len;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// The documents at the root of the data directory that are backed up. Not
/// `backup.json`: a copy must not write into the backup of the original. Nor `originals-key`, which
/// opens the storage to whoever has the backup and its passphrase of that day.
const ROOT_DOCS: [&str; 3] = ["instance.json", "config.toml", "watch.json"];
const CUT_PREFIX: &str = "backup-cut-";
/// Written first into every cut: only a folder that has it is fotela's to remove.
const CUT_MARK: &str = ".fotela-cut";

/// Everything that changes in place, copied. The copy is removed on drop.
pub struct Cut {
    dir: PathBuf,
    /// Relative to `dir`, as they are in the data directory.
    files: Vec<String>,
    libraries: Vec<LibraryDoc>,
    /// Sealed journal segments, relative to the data directory.
    sealed: Vec<String>,
    /// The keyring on the disk is not the one in memory, which the cut has.
    keyring: Option<Problem>,
}

impl Cut {
    /// Puts a document of the backup's own into it.
    pub fn add(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        atomic_write_private(&self.dir.join(name), bytes, false)?;
        self.files.push(name.to_owned());
        Ok(())
    }
}

impl Drop for Cut {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// What is wrong with a file that should be in the backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrong {
    Missing,
    Damaged,
    Unreadable,
}

impl Wrong {
    pub fn name(self) -> &'static str {
        match self {
            Wrong::Missing => "missing",
            Wrong::Damaged => "damaged",
            Wrong::Unreadable => "unreadable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub library: Option<LibraryId>,
    /// `None` when the file is a sidecar that could not be read.
    pub asset_id: Option<String>,
    /// For a person: the locator, or the sidecar's key.
    pub file: String,
    pub wrong: Wrong,
}

/// A sidecar or a sealed journal segment an earlier backup has and the data
/// directory has not, and no purge explains.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gone {
    /// `None` when the whole library is gone.
    pub library: Option<LibraryId>,
    /// For a person: its name below `meta/`.
    pub file: String,
}

/// An original, as its sidecar describes it.
struct Expected {
    library: LibraryId,
    asset_id: String,
    locator: Locator,
    hash: ContentHash,
    path: PathBuf,
}

#[derive(Default)]
struct Originals {
    /// By the name restic is given.
    files: BTreeMap<String, Expected>,
    problems: Vec<Problem>,
}

/// An original that goes beside restic's files, as its library has them in a storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Original {
    pub library: LibraryId,
    pub asset_id: String,
    pub locator: Locator,
    pub hash: ContentHash,
    pub size: u64,
    /// How long its sealed file has to be.
    pub sealed: u64,
}

/// What one backup reads where it lies.
pub struct FileSet {
    /// Sidecars and sealed segments, relative to the data directory.
    plain: Vec<String>,
    own: Originals,
    external: BTreeMap<LibraryId, Originals>,
    /// Of the libraries with a storage, in the order of the asset ids.
    beside: Vec<Original>,
    libraries: Vec<LibraryDoc>,
}

impl FileSet {
    /// The originals that restic is not given.
    pub fn beside(&self) -> &[Original] {
        &self.beside
    }
}

/// How one push runs.
pub struct Run<'a> {
    pub tags: Vec<String>,
    pub parent: Option<&'a str>,
    pub progress: &'a (dyn Fn(Progress) + Sync),
    pub stop: &'a AtomicBool,
}

#[derive(Debug)]
pub struct PushedFiles {
    /// `None` when there was nothing to push.
    pub pushed: Option<Pushed>,
    pub problems: Vec<Problem>,
}

/// A reader of a data directory that can go to another thread.
pub struct BackupSource {
    stores: Stores,
    root: PathBuf,
}

fn private_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder
    };
    #[cfg(not(unix))]
    let builder = fs::DirBuilder::new();
    builder.create(path).map_err(io_err(path))
}

/// A new private folder below `scratch`, marked: if the process is killed, the
/// next cut removes it.
pub(super) fn new_scratch(scratch: &Path) -> Result<PathBuf> {
    fs::create_dir_all(scratch).map_err(io_err(scratch))?;
    let dir = scratch.join(unique_name(CUT_PREFIX));
    private_dir(&dir)?;
    fs::write(dir.join(CUT_MARK), b"").map_err(io_err(&dir))?;
    Ok(dir)
}

/// Every file below `dir` that is not hidden, nor below a hidden folder, as
/// `/`-separated names below `root`.
fn walk(root: &Path, dir: &Path, skip: &[&str]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    if !dir.is_dir() {
        return Ok(out);
    }
    let walker = walkdir::WalkDir::new(dir)
        .min_depth(1)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !name.starts_with('.') && !(e.depth() == 1 && skip.contains(&name.as_ref()))
        });
    for entry in walker {
        let entry = entry.map_err(|e| StoreError::Io {
            path: e.path().unwrap_or(dir).to_owned(),
            source: e.into(),
        })?;
        if entry.file_type().is_file() {
            out.push(relative(root, entry.path())?);
        }
    }
    Ok(out)
}

pub(super) fn relative(root: &Path, path: &Path) -> Result<String> {
    let parts: Option<Vec<&str>> = path
        .strip_prefix(root)
        .ok()
        .and_then(|rel| rel.components().map(|c| c.as_os_str().to_str()).collect());
    parts
        .map(|p| p.join("/"))
        .ok_or_else(|| StoreError::Other(format!("non-UTF-8 file name: {}", path.display())))
}

/// The hash of an original's content; `None` when stopped.
pub(super) fn hash_original(stores: &Stores, lib: &LibraryId, loc: &Locator, stop: &AtomicBool) -> Result<Option<ContentHash>> {
    let mut content = stores.open(lib, loc)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 18];
    loop {
        if stop.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let read = content.read(&mut buf);
        match read.map_err(|e| StoreError::away(&e).unwrap_or_else(|| io_err(Path::new(loc.as_str()))(e)))? {
            0 => return Ok(Some(ContentHash::from_bytes(hasher.finalize().as_bytes()))),
            n => hasher.update(&buf[..n]),
        };
    }
}

pub(super) fn is_missing(e: &StoreError) -> bool {
    matches!(e, StoreError::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound)
}

impl Stores {
    /// Copy everything that changes in place into a new private folder below
    /// `scratch`. Call where nothing writes. Reads the data directory only.
    pub fn take_cut(&self, scratch: &Path) -> Result<Cut> {
        fs::create_dir_all(scratch).map_err(io_err(scratch))?;
        // What a killed process left; this one holds the data directory.
        for entry in fs::read_dir(scratch).map_err(io_err(scratch))?.flatten() {
            let left = entry.file_name().to_string_lossy().starts_with(CUT_PREFIX);
            if left && entry.file_type().is_ok_and(|t| t.is_dir()) && entry.path().join(CUT_MARK).is_file() {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        let dir = new_scratch(scratch)?;
        // From here on dropping it removes the folder, also on an error.
        let mut cut = Cut {
            dir,
            files: Vec::new(),
            libraries: self.libraries()?,
            sealed: Vec::new(),
            keyring: None,
        };
        let places = self.places();
        let root = places.root();
        let mut copied: Vec<String> = Vec::new();
        for name in ROOT_DOCS {
            if root.join(name).is_file() {
                copied.push(name.to_owned());
            }
        }
        copied.extend(walk(root, &root.join("meta").join("system"), &[])?);
        for lib in &cut.libraries {
            copied.extend(walk(root, &places.meta_dir(&lib.library_id)?, &["assets", "journal"])?);
        }
        for name in copied {
            let (from, to) = (root.join(&name), cut.dir.join(&name));
            fs::create_dir_all(to.parent().expect("inside the cut")).map_err(io_err(&to))?;
            fs::copy(&from, &to).map_err(io_err(&from))?;
            cut.files.push(name);
        }
        for lib in cut.libraries.clone() {
            let files = places.journal_files(&lib.library_id)?;
            let journal = relative(root, &places.meta_dir(&lib.library_id)?.join("journal"))?;
            cut.sealed.extend(files.sealed.into_iter().map(|s| format!("{journal}/{s}")));
            if let Some((name, bytes)) = files.current {
                let name = format!("{journal}/{name}");
                let to = cut.dir.join(&name);
                fs::create_dir_all(to.parent().expect("inside the cut")).map_err(io_err(&to))?;
                fs::write(&to, bytes).map_err(io_err(&to))?;
                cut.files.push(name);
            }
        }
        if let Some((name, keyring)) = places.keyring() {
            atomic_write_private(&cut.dir.join(name), &keyring, false)?;
            cut.files.push(name.to_owned());
            let wrong = match fs::read(root.join(name)) {
                Ok(there) if there == keyring => None,
                Ok(_) => Some(Wrong::Damaged),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Wrong::Missing),
                Err(_) => Some(Wrong::Unreadable),
            };
            cut.keyring = wrong.map(|wrong| Problem {
                library: None,
                asset_id: None,
                file: name.to_owned(),
                wrong,
            });
        }
        Ok(cut)
    }

    /// A reader of the same data directory that can go to another thread.
    pub fn backup_source(&self) -> Result<BackupSource> {
        Ok(BackupSource {
            stores: self.again()?,
            root: self.places().root().to_owned(),
        })
    }
}

/// The stores of a data directory that is being restored, with the `keys` of an encrypted one.
fn restored(root: &Path, keys: Option<&Keys>) -> Result<Stores> {
    match keys {
        None => Stores::open_with(root, Durability::Flush),
        Some(keys) => SealedStore::open(root, root, Durability::Flush, Fence::new(), keys.clone()).and_then(Stores::sealed),
    }
}

/// Make the folders a data directory has even when nothing is in them, which a
/// backup does not hold: call on one that was just restored.
pub fn complete_restored(root: &Path, keys: Option<&Keys>) -> Result<()> {
    for name in ["meta", "originals"] {
        let dir = root.join(name);
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
    }
    let stores = restored(root, keys)?;
    for lib in stores.libraries()? {
        let meta = stores.places().meta_dir(&lib.library_id)?;
        let mut dirs = vec![meta.join("assets"), meta.join("journal")];
        if lib.external_root.is_none() {
            dirs.push(stores.places().staging_dir(&lib.library_id)?);
        }
        for dir in dirs {
            fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        }
    }
    Ok(())
}

/// Keeps the key of `access` in a data directory that is being restored, sealed, once its keyring is there.
pub fn keep_storage_key(root: &Path, keys: &Keys, access: &Access) -> Result<()> {
    restored(root, Some(keys))?.put_doc(&DocScope::Instance, ORIGINALS_KEY, access.key_text().as_bytes())
}

/// Puts the document `name` of a data directory that is being restored aside as `aside`, and
/// gives what it holds; `None` when there is none. A sealed one opens under its own name only,
/// so it is sealed again.
pub fn set_aside(root: &Path, keys: Option<&Keys>, name: &str, aside: &str) -> Result<Option<Vec<u8>>> {
    if !root.join(name).is_file() {
        return Ok(None);
    }
    let stores = restored(root, keys)?;
    let text = stores.get_doc(&DocScope::Instance, name)?;
    if let Some(text) = &text {
        stores.put_doc(&DocScope::Instance, aside, text)?;
        stores.delete_doc(&DocScope::Instance, name)?;
    }
    Ok(text)
}

fn beside_of(library: &LibraryId, sidecar: &Sidecar) -> Vec<Original> {
    let one = |blob: &BlobEntry| Original {
        library: library.clone(),
        asset_id: sidecar.asset_id.to_string(),
        locator: blob.locator.clone(),
        hash: blob.content_hash.clone(),
        size: blob.size,
        sealed: sealed_len(blob.size),
    };
    sidecar.blobs.iter().map(one).collect()
}

/// New photos come last, so that a list differs little from the one before. The originals of one
/// photo stay in the order of its sidecar.
fn in_order(originals: &mut [Original]) {
    originals.sort_by(|a, b| a.asset_id.cmp(&b.asset_id));
}

impl BackupSource {
    /// Sidecars, the originals they name, and the cut's sealed segments. Call
    /// after the cut was taken.
    pub fn files(&self, cut: &Cut) -> Result<FileSet> {
        let mut set = FileSet {
            plain: cut.sealed.clone(),
            own: Originals::default(),
            external: BTreeMap::new(),
            beside: Vec::new(),
            libraries: cut.libraries.clone(),
        };
        set.own.problems.extend(cut.keyring.clone());
        for lib in &cut.libraries {
            let id = &lib.library_id;
            let external = lib.external_root.is_some();
            if external {
                set.external.entry(id.clone()).or_default();
            }
            for key in self.stores.list_sidecars(id)? {
                let key = key?;
                let name = relative(&self.root, &self.stores.places().sidecar_path(id, &key)?)?;
                let bytes = self.stores.get_sidecar(id, &key);
                if matches!(bytes, Ok(None)) {
                    // Gone since it was listed; `gone` says so when it matters.
                    continue;
                }
                let originals = match set.external.get_mut(id) {
                    Some(o) => o,
                    None => &mut set.own,
                };
                match bytes.ok().flatten().and_then(|b| SidecarFile::parse(&b).ok()) {
                    Some(SidecarFile::Asset(sidecar)) if self.stores.has_storage(id) => {
                        set.beside.extend(beside_of(id, &sidecar));
                    }
                    Some(SidecarFile::Asset(sidecar)) => {
                        for blob in &sidecar.blobs {
                            self.expect(lib, sidecar.asset_id.as_str(), blob, originals);
                        }
                    }
                    Some(SidecarFile::Stub(_)) => {}
                    None => set.own.problems.push(Problem {
                        library: Some(id.clone()),
                        asset_id: None,
                        file: key.to_string(),
                        wrong: Wrong::Unreadable,
                    }),
                }
                set.plain.push(name);
            }
        }
        in_order(&mut set.beside);
        Ok(set)
    }

    /// The data directory itself.
    pub fn stores(&self) -> &Stores {
        &self.stores
    }

    /// The originals that go beside restic's files, as their sidecars name them now. A sidecar
    /// that cannot be read is passed over: [`BackupSource::files`] names it.
    pub fn originals_beside(&self) -> Result<Vec<Original>> {
        let mut all = Vec::new();
        for id in self.stores.libraries()?.iter().map(|lib| &lib.library_id) {
            if !self.stores.has_storage(id) {
                continue;
            }
            for key in self.stores.list_sidecars(id)? {
                let bytes = self.stores.get_sidecar(id, &key?).ok().flatten();
                if let Some(SidecarFile::Asset(sidecar)) = bytes.and_then(|b| SidecarFile::parse(&b).ok()) {
                    all.extend(beside_of(id, &sidecar));
                }
            }
        }
        in_order(&mut all);
        Ok(all)
    }

    /// One original a sidecar names: into the list, and into the problems when it is not as described.
    fn expect(&self, lib: &LibraryDoc, asset_id: &str, blob: &BlobEntry, into: &mut Originals) {
        let id = &lib.library_id;
        let mut wrong = |wrong| {
            into.problems.push(Problem {
                library: Some(id.clone()),
                asset_id: Some(asset_id.to_owned()),
                file: blob.locator.to_string(),
                wrong,
            })
        };
        let (path, root) = match self.stores.external(id) {
            Some(external) => (external.blob_path(id, &blob.locator), external.root().to_owned()),
            None => (self.stores.places().original_path(id, &blob.locator), self.root.clone()),
        };
        let named = path.and_then(|path| Ok((relative(&root, &path)?, path)));
        let Ok((name, path)) = named else {
            return wrong(Wrong::Unreadable);
        };
        match self.stores.stat(id, &blob.locator) {
            Ok(None) => return wrong(Wrong::Missing),
            Ok(Some(BlobStat { len })) if len != blob.size => wrong(Wrong::Damaged),
            Ok(Some(_)) => {}
            // Into the backup as it is: part of a photo may still be worth something.
            Err(e) if e.is_damage() => wrong(Wrong::Damaged),
            Err(_) => return wrong(Wrong::Unreadable),
        }
        into.files.insert(
            name,
            Expected {
                library: id.clone(),
                asset_id: asset_id.to_owned(),
                locator: blob.locator.clone(),
                hash: blob.content_hash.clone(),
                path,
            },
        );
    }

    /// Push sidecars, sealed segments and the originals of fotela's own
    /// libraries. Every original restic read is hashed against its sidecar.
    pub fn push_files(&self, repo: &Repo, set: &FileSet, run: &Run<'_>) -> std::result::Result<PushedFiles, ToolError> {
        self.push_originals(repo, &self.root, &set.plain, &set.own, run)
    }

    /// Push the files of one external library; `None` when its folder cannot be reached.
    pub fn push_external(
        &self,
        repo: &Repo,
        lib: &LibraryId,
        set: &FileSet,
        run: &Run<'_>,
    ) -> std::result::Result<Option<PushedFiles>, ToolError> {
        let (Some(store), Some(originals)) = (self.stores.external(lib), set.external.get(lib)) else {
            return Ok(None);
        };
        if !store.online() {
            return Ok(None);
        }
        let root = store.root().to_owned();
        self.push_originals(repo, &root, &[], originals, run).map(Some)
    }

    fn push_originals(
        &self,
        repo: &Repo,
        cwd: &Path,
        plain: &[String],
        originals: &Originals,
        run: &Run<'_>,
    ) -> std::result::Result<PushedFiles, ToolError> {
        let mut problems = originals.problems.clone();
        if plain.is_empty() && originals.files.is_empty() {
            return Ok(PushedFiles { pushed: None, problems });
        }
        let mut names = originals.files.keys().chain(plain).map(OsString::from);
        let pushed = repo.push(Push {
            cwd,
            files: &mut names,
            tags: &run.tags,
            parent: run.parent,
            progress: run.progress,
            stop: run.stop,
        })?;
        let known: HashSet<(Option<LibraryId>, String)> = problems.iter().map(|p| (p.library.clone(), p.file.clone())).collect();
        let mut add = |of: &Expected, wrong| {
            if !known.contains(&(Some(of.library.clone()), of.locator.to_string())) {
                problems.push(Problem {
                    library: Some(of.library.clone()),
                    asset_id: Some(of.asset_id.clone()),
                    file: of.locator.to_string(),
                    wrong,
                });
            }
        };
        let mut reported = BTreeSet::new();
        for name in &pushed.read {
            let Some((name, of)) = name.to_str().and_then(|n| originals.files.get_key_value(n)) else {
                continue;
            };
            let wrong = match hash_original(&self.stores, &of.library, &of.locator, run.stop) {
                Ok(None) => return Err(ToolError::Stopped),
                Ok(Some(hash)) if hash == of.hash => continue,
                Ok(Some(_)) => Wrong::Damaged,
                Err(e) if e.is_damage() => Wrong::Damaged,
                Err(e) if is_missing(&e) => Wrong::Missing,
                Err(_) => Wrong::Unreadable,
            };
            reported.insert(name);
            add(of, wrong);
        }
        if pushed.unreadable {
            // Restic left something out and does not say it in a form to rely on.
            for (name, of) in &originals.files {
                if reported.contains(name) {
                    continue;
                }
                match fs::File::open(&of.path) {
                    Ok(_) => continue,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => add(of, Wrong::Missing),
                    Err(_) => add(of, Wrong::Unreadable),
                }
                reported.insert(name);
            }
            for name in plain {
                if fs::File::open(cwd.join(name)).is_err() {
                    problems.push(Problem {
                        library: None,
                        asset_id: None,
                        file: name.clone(),
                        wrong: Wrong::Unreadable,
                    });
                }
            }
            // Readable again by now: the backup is without it all the same.
            if problems.is_empty() {
                problems.push(Problem {
                    library: None,
                    asset_id: None,
                    file: "a file that could not be read at the time".into(),
                    wrong: Wrong::Unreadable,
                });
            }
        }
        Ok(PushedFiles {
            pushed: Some(pushed),
            problems,
        })
    }

    /// Push the cut. With it the backup exists. Anything left out is an error:
    /// fotela has just written these files itself.
    pub fn push_cut(&self, repo: &Repo, cut: &Cut, run: &Run<'_>) -> std::result::Result<Pushed, ToolError> {
        let mut names = cut.files.iter().map(OsString::from);
        let pushed = repo.push(Push {
            cwd: &cut.dir,
            files: &mut names,
            tags: &run.tags,
            parent: run.parent,
            progress: run.progress,
            stop: run.stop,
        })?;
        if pushed.unreadable {
            // Without all of it this is no backup; it must not be taken for one.
            repo.forget(std::slice::from_ref(&pushed.snapshot))?;
            return Err(ToolError::Failed {
                what: "backup",
                message: "the copied metadata could not be read back".into(),
            });
        }
        Ok(pushed)
    }

    /// What the snapshot `earlier` (a *files* part) has of the metadata and
    /// `set` has not: lost, unless `purged` (how often each content was, by
    /// library) explains it. Not the sidecars of external libraries, whose
    /// files are the person's to remove.
    pub fn gone(
        &self,
        repo: &Repo,
        earlier: &str,
        set: &FileSet,
        purged: &BTreeMap<LibraryId, Vec<(ContentHash, u32)>>,
    ) -> std::result::Result<Vec<Gone>, ToolError> {
        let here: HashSet<&str> = set.plain.iter().map(String::as_str).collect();
        let places = self.stores.places();
        let folder = |lib: &LibraryDoc| places.meta_dir(&lib.library_id).and_then(|dir| relative(&self.root, &dir));
        let folders: Vec<(String, &LibraryDoc)> = (set.libraries.iter())
            .filter_map(|lib| Some((folder(lib).ok()?, lib)))
            .collect();
        let explained: BTreeMap<&LibraryId, _> = (purged.iter())
            .map(|(id, purged)| (id, places.was_purged(id, purged)))
            .collect();
        let mut out = Vec::new();
        for name in repo.list_files(earlier, "/meta")? {
            if here.contains(name.as_str()) {
                continue;
            }
            let found = (folders.iter()).find_map(|(folder, lib)| Some((*lib, name.strip_prefix(folder)?.strip_prefix('/')?)));
            if let Some((lib, sidecar)) = found.and_then(|(lib, file)| Some((lib, file.strip_prefix("assets/")?))) {
                let id = &lib.library_id;
                if lib.external_root.is_some() || explained.get(id).is_some_and(|purged| purged(sidecar)) {
                    continue;
                }
            }
            out.push(Gone {
                library: found.map(|(lib, _)| lib.library_id.clone()),
                file: name.trim_start_matches("meta/").to_owned(),
            });
        }
        Ok(out)
    }
}

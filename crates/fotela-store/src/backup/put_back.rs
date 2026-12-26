//! Reading single files back out of a backup, for an original or a sidecar the
//! data directory has lost. Where a file lies in a snapshot is known here
//! only: the layers above name it by its locator or its sidecar's key.

use super::restic::{Repo, Restoring, ToolError};
use super::set::{hash_file, new_scratch, relative};
use crate::fsutil::io_err;
use crate::{BlobStat, BlobStore, MetaStore, Result, Staged, Stores};
use fotela_protocol::{AssetId, ContentHash, LibraryId, Locator, SidecarKey};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// A private folder a backup's files come out into. Removed on drop, and by
/// the next cut when the process was killed.
pub struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    pub fn new(below: &Path) -> Result<Scratch> {
        Ok(Scratch {
            dir: new_scratch(below)?,
        })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A file by its place in a backup.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Candidate(String);

impl Candidate {
    /// Its place in the data directory, for a person to read.
    pub fn shown(&self) -> &str {
        &self.0
    }

    /// The folder it is in, as restic names one.
    fn folder(&self) -> String {
        match self.0.rsplit_once('/') {
            Some((folder, _)) => format!("/{folder}"),
            None => "/".into(),
        }
    }
}

/// Above this many folders the whole snapshot is listed instead.
const FOLDERS: usize = 32;

/// Reads a data directory and stages into it, on a thread that is not the
/// writer's. It writes nothing but staged files, and those only while the
/// data directory is still this process's.
pub struct PutBackSource {
    stores: Stores,
}

impl Stores {
    pub fn put_back_source(&self) -> Result<PutBackSource> {
        let plain = self.plain()?;
        let (durability, fence) = plain.writing();
        Ok(PutBackSource {
            stores: Stores::open_fenced(plain.root(), plain.root(), durability, fence)?,
        })
    }
}

impl PutBackSource {
    pub fn original(&self, lib: &LibraryId, locator: &Locator) -> Result<Candidate> {
        let plain = self.stores.plain()?;
        relative(plain.root(), &plain.blob_path(lib, locator)?).map(Candidate)
    }

    pub fn sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<Candidate> {
        let plain = self.stores.plain()?;
        relative(plain.root(), &plain.sidecar_path(lib, key)?).map(Candidate)
    }

    /// Where the sidecar of a new asset with this original would be.
    pub fn sidecar_key(&self, lib: &LibraryId, locator: &Locator) -> Result<SidecarKey> {
        self.stores.sidecar_key(lib, locator, &AssetId::from_u128(0))
    }

    /// For reading originals.
    pub fn blobs(&self) -> &dyn BlobStore {
        &self.stores
    }

    /// The sidecars a snapshot has of the libraries given by id and slug.
    pub fn sidecars_in(
        &self,
        repo: &Repo,
        snapshot: &str,
        libraries: &[(LibraryId, String)],
        stop: &AtomicBool,
    ) -> std::result::Result<Vec<(LibraryId, SidecarKey, Candidate)>, ToolError> {
        let folders: Vec<(String, &LibraryId)> = (libraries.iter())
            .map(|(id, slug)| (format!("meta/{slug}/assets/"), id))
            .collect();
        let below: Vec<String> = (folders.iter())
            .map(|(folder, _)| format!("/{}", folder.trim_end_matches('/')))
            .collect();
        if below.is_empty() {
            return Ok(Vec::new());
        }
        Ok(repo
            .list_sizes(snapshot, &below, stop)?
            .into_iter()
            .filter_map(|(name, _)| {
                let (folder, id) = folders.iter().find(|(folder, _)| name.starts_with(folder))?;
                let key = SidecarKey::from_raw(&name[folder.len()..]);
                Some(((*id).clone(), key, Candidate(name)))
            })
            .collect())
    }

    /// The folder of all sidecars of a library, for [`PutBackSource::fetch`].
    pub fn all_sidecars(&self, slug: &str) -> Candidate {
        Candidate(format!("meta/{slug}/assets"))
    }

    /// The hashes of the uploads that are not settled yet. An original without
    /// a sidecar that is one of theirs is the upload sweep's to finish.
    pub fn uploading(&self, lib: &LibraryId) -> Result<std::collections::HashSet<ContentHash>> {
        let area = self.stores.upload_area();
        let states = area.list(lib)?.into_iter().filter(|e| e.has_state);
        Ok(states.filter_map(|e| area.state(lib, &e.id).ok().flatten()?.hash).collect())
    }

    pub fn stat(&self, lib: &LibraryId, locator: &Locator) -> Result<Option<BlobStat>> {
        self.stores.stat(lib, locator)
    }

    pub fn has_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<bool> {
        Ok(self.stores.get_sidecar(lib, key)?.is_some())
    }

    /// The hash of an original as it is now; `None` when stopped.
    pub fn hash(&self, lib: &LibraryId, locator: &Locator, stop: &AtomicBool) -> Result<Option<ContentHash>> {
        let path = self.stores.plain()?.blob_path(lib, locator)?;
        hash_file(&path, stop).map_err(io_err(&path))
    }

    /// Which of `wanted` the snapshot has, each with its size there.
    pub fn held(
        &self,
        repo: &Repo,
        snapshot: &str,
        wanted: &[&Candidate],
        stop: &AtomicBool,
    ) -> std::result::Result<std::collections::HashMap<Candidate, u64>, ToolError> {
        let folders: std::collections::BTreeSet<String> = wanted.iter().map(|c| c.folder()).collect();
        let below: Vec<String> = if folders.len() > FOLDERS {
            vec!["/".into()]
        } else {
            folders.into_iter().collect()
        };
        let wanted: std::collections::HashSet<&Candidate> = wanted.iter().copied().collect();
        Ok(repo
            .list_sizes(snapshot, &below, stop)?
            .into_iter()
            .map(|(name, size)| (Candidate(name), size))
            .filter(|(candidate, _)| wanted.contains(candidate))
            .collect())
    }

    /// Bring files out of a snapshot into `scratch`. Which came out is told
    /// by [`PutBackSource::staged`] and [`PutBackSource::read`], not by this.
    pub fn fetch(
        &self,
        repo: &Repo,
        snapshot: &str,
        files: &[&Candidate],
        scratch: &Scratch,
        stop: &AtomicBool,
    ) -> std::result::Result<(), ToolError> {
        let only: Vec<String> = files.iter().map(|c| c.0.clone()).collect();
        repo.restore_with(
            snapshot,
            &scratch.dir,
            &Restoring {
                only: Some(&only),
                progress: &|_| {},
                stop,
            },
        )
    }

    /// An original that was fetched, staged in its library and flushed; `None`
    /// when it did not come out. The caller compares its hash.
    pub fn staged(&self, lib: &LibraryId, file: &Candidate, scratch: &Scratch) -> Result<Option<Staged>> {
        let path = scratch.dir.join(&file.0);
        let mut from = match fs::File::open(&path) {
            Ok(from) => from,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_err(&path)(e)),
        };
        let staged = self.stores.stage(lib, &mut from)?;
        drop(from);
        let _ = fs::remove_file(&path);
        self.stores.sync_staged(&[&staged])?;
        Ok(Some(staged))
    }

    /// A sidecar that was fetched; `None` when it did not come out.
    pub fn read(&self, file: &Candidate, scratch: &Scratch) -> Result<Option<Vec<u8>>> {
        let path = scratch.dir.join(&file.0);
        match fs::read(&path) {
            Ok(bytes) => {
                let _ = fs::remove_file(&path);
                Ok(Some(bytes))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_err(&path)(e)),
        }
    }
}

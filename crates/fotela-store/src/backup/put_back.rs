//! Reading single files back out of a backup, for an original or a sidecar the
//! data directory has lost. Where a file lies in a snapshot is known here
//! only: the layers above name it by its locator or its sidecar's key.

use super::copies::Copies;
use super::places::Copied;
use super::restic::{Repo, Restoring, ToolError};
use super::set::{hash_original, is_missing, new_scratch, relative};
use crate::fsutil::io_err;
use crate::{BlobStat, BlobStore, MetaStore, Result, Staged, Stores};
use fotela_protocol::{AssetId, ContentHash, LibraryId, Locator, SidecarKey};
use std::fs;
use std::io::{ErrorKind, Read};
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

    /// The folder, which [`Copies::at`](super::Copies::at) reads what came out from.
    pub fn folder(&self) -> &Path {
        &self.dir
    }

    /// What a snapshot of the data directory calls the original that
    /// [`Copies`](super::Copies) would call `name`: the two lay them out alike.
    pub fn copy_place(library: &LibraryId, name: &str) -> String {
        format!("originals/{library}/{}/{name}", &name[..2])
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
        Ok(PutBackSource { stores: self.again()? })
    }
}

impl PutBackSource {
    pub fn original(&self, lib: &LibraryId, locator: &Locator) -> Result<Candidate> {
        self.candidate(&self.stores.places().original_path(lib, locator)?)
    }

    pub fn sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<Candidate> {
        self.candidate(&self.stores.places().sidecar_path(lib, key)?)
    }

    fn candidate(&self, path: &Path) -> Result<Candidate> {
        relative(self.stores.places().root(), path).map(Candidate)
    }

    /// Where the sidecar of a new asset with this original would be.
    pub fn sidecar_key(&self, lib: &LibraryId, locator: &Locator) -> Result<SidecarKey> {
        self.stores.sidecar_key(lib, locator, &AssetId::from_u128(0))
    }

    pub fn stores(&self) -> &Stores {
        &self.stores
    }

    /// For reading originals.
    pub fn blobs(&self) -> &dyn BlobStore {
        &self.stores
    }

    /// The sidecars a snapshot has of these libraries.
    pub fn sidecars_in(
        &self,
        repo: &Repo,
        snapshot: &str,
        libraries: &[LibraryId],
        stop: &AtomicBool,
    ) -> std::result::Result<Vec<(LibraryId, SidecarKey, Candidate)>, ToolError> {
        let mut folders = Vec::new();
        for id in libraries {
            let Candidate(folder) = self.all_sidecars(id).map_err(|e| ToolError::Failed {
                what: "ls",
                message: e.to_string(),
            })?;
            folders.push((format!("{folder}/"), id));
        }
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
                let key = self.stores.places().sidecar_at(&name[folder.len()..])?;
                Some(((*id).clone(), key, Candidate(name)))
            })
            .collect())
    }

    /// The folder of all sidecars of a library, for [`PutBackSource::fetch`].
    pub fn all_sidecars(&self, lib: &LibraryId) -> Result<Candidate> {
        self.candidate(&self.stores.places().meta_dir(lib)?.join("assets"))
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

    /// Remembers that an original was found damaged.
    pub fn doubt(&self, lib: &LibraryId, locator: &Locator) -> Result<()> {
        self.stores.doubt(lib, locator)
    }

    pub fn has_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<bool> {
        Ok(self.stores.get_sidecar(lib, key)?.is_some())
    }

    /// The hash of an original as it is now; `None` when stopped.
    pub fn hash(&self, lib: &LibraryId, locator: &Locator, stop: &AtomicBool) -> Result<Option<ContentHash>> {
        hash_original(&self.stores, lib, locator, stop)
    }

    /// Which of `wanted` the snapshot has, each with the length of its content there.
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
            .filter_map(|(candidate, size)| Some((candidate, self.stores.places().content_len(size)?)))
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
    /// when it did not come out, or does not open. The caller compares its hash.
    pub fn staged(&self, lib: &LibraryId, file: &Candidate, scratch: &Scratch) -> Result<Option<Staged>> {
        let staged = self.with_copy(lib, Copied::Original, file, scratch, |from| self.stores.stage(lib, from))?;
        if let Some(staged) = &staged {
            self.stores.sync_staged(&[staged])?;
        }
        Ok(staged)
    }

    /// Whether the backup folder has a copy of the original, or one that is called damaged, with a
    /// content of `size` bytes.
    pub fn has_copy(&self, copies: &Copies, lib: &LibraryId, locator: &Locator, size: u64) -> Result<bool> {
        let have = copies.look(lib, &self.stores.copy_name(locator)?)?;
        let mut lengths = [have.whole, have.damaged].into_iter().flatten();
        Ok(lengths.any(|len| self.stores.places().content_len(len) == Some(size)))
    }

    /// An original staged from its copy in the backup folder, which stays as it is; `None` when no
    /// copy there can be read and has this hash. One that is called damaged may be whole after all.
    pub fn staged_copy(&self, copies: &Copies, lib: &LibraryId, locator: &Locator, hash: &ContentHash) -> Result<Option<Staged>> {
        for damaged in [false, true] {
            let Some(content) = self.stores.open_copied(copies, lib, locator, damaged)? else {
                continue;
            };
            let mut content = Noting { content, failed: false };
            match self.stores.stage(lib, &mut content) {
                Ok(staged) if staged.content_hash() == hash => return Ok(Some(staged)),
                Ok(_) => {}
                // The copy's fault, and not that of the disk it is staged on.
                Err(_) if content.failed => {}
                Err(e) => return Err(e),
            }
        }
        Ok(None)
    }

    /// A sidecar that was fetched; `None` when it did not come out, or does not open.
    pub fn read(&self, lib: &LibraryId, file: &Candidate, scratch: &Scratch) -> Result<Option<Vec<u8>>> {
        self.with_copy(lib, Copied::Sidecar, file, scratch, |from| {
            let mut bytes = Vec::new();
            from.read_to_end(&mut bytes).map_err(io_err(Path::new(&file.0)))?;
            Ok(bytes)
        })
    }

    /// What `take` makes of the content of a file that was fetched, which is then removed. One
    /// that does not open is as good as not there: an older backup may have it whole.
    fn with_copy<T>(
        &self,
        lib: &LibraryId,
        what: Copied,
        file: &Candidate,
        scratch: &Scratch,
        take: impl FnOnce(&mut dyn Read) -> Result<T>,
    ) -> Result<Option<T>> {
        let path = scratch.dir.join(&file.0);
        let opened = self.stores.places().open_copy(lib, what, &path);
        let taken = match opened.map_err(io_err(&path)) {
            Ok(mut from) => take(&mut *from),
            Err(e) if is_missing(&e) => return Ok(None),
            Err(e) => Err(e),
        };
        match taken {
            Err(e) if !e.is_damage() => Err(e),
            taken => {
                let _ = fs::remove_file(&path);
                Ok(taken.ok())
            }
        }
    }
}

/// Remembers whether it was the reading that failed.
struct Noting {
    content: Box<dyn Read>,
    failed: bool,
}

impl Read for Noting {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.content
            .read(buf)
            .inspect_err(|e| self.failed |= e.kind() != ErrorKind::Interrupted)
    }
}

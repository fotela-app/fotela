//! Where the files of an encrypted data directory lie, for its backup, which holds them as they are.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use fotela_protocol::{ContentHash, LibraryId, Locator, SidecarKey};
use fotela_seal::{ContainerReader, Kind, plain_len};

use super::keys::KEYRING;
use super::{SealedStore, blob_id};
use crate::backup::places::{Copied, JournalFiles, Places, WasPurged};
use crate::{Fence, Result};

impl Places for SealedStore {
    fn root(&self) -> &Path {
        &self.root
    }

    fn fence(&self) -> Fence {
        self.fence.clone()
    }

    /// From memory: one that was damaged on the disk is still whole here, and nothing else opens
    /// the library.
    fn keyring(&self) -> Option<(&'static str, Vec<u8>)> {
        Some((KEYRING, self.keys.to_bytes()))
    }

    fn meta_dir(&self, lib: &LibraryId) -> Result<PathBuf> {
        Ok(self.library(lib)?.meta)
    }

    fn staging_dir(&self, lib: &LibraryId) -> Result<PathBuf> {
        Ok(self.library(lib)?.staging)
    }

    fn original_path(&self, lib: &LibraryId, loc: &Locator) -> Result<PathBuf> {
        self.library(lib)?.originals.local.path(blob_id(loc)?)
    }

    fn sidecar_path(&self, lib: &LibraryId, key: &SidecarKey) -> Result<PathBuf> {
        self.library(lib)?.sidecars.path(key.as_str())
    }

    fn sidecar_at(&self, place: &str) -> Option<SidecarKey> {
        let (folder, name) = place.split_once('/')?;
        name.starts_with(folder).then(|| SidecarKey::from_raw(name))
    }

    fn journal_files(&self, lib: &LibraryId) -> Result<JournalFiles> {
        self.files_of_journal(lib)
    }

    fn content_len(&self, size: u64) -> Option<u64> {
        plain_len(size).ok()
    }

    fn open_copy(&self, lib: &LibraryId, what: Copied, path: &Path) -> io::Result<Box<dyn Read>> {
        let library = self.library(lib).map_err(io::Error::other)?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let kind = match what {
            Copied::Original => Kind::Original,
            Copied::Sidecar => Kind::Sidecar,
        };
        let opened = ContainerReader::open(&library.scope, kind, name, fs::File::open(path)?)?;
        Ok(Box::new(opened))
    }

    fn was_purged<'a>(&self, lib: &LibraryId, purged: &'a [(ContentHash, u32)]) -> WasPurged<'a> {
        let Ok(library) = self.library(lib) else {
            return Box::new(|_| false);
        };
        let names = |(hash, times): &(ContentHash, u32)| {
            let (scope, hash) = (library.scope.clone(), hash.to_bytes());
            (0..*times).map(move |n| scope.blob_id(&hash, n))
        };
        let names: HashSet<String> = purged.iter().flat_map(names).collect();
        Box::new(move |place| place.rsplit('/').next().is_some_and(|name| names.contains(name)))
    }
}

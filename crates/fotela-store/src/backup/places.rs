//! Where the files a backup reads lie, and what a file it gave back holds.

use crate::plain::{PlainStore, STAGING};
use crate::{Fence, Result};
use fotela_protocol::{ContentHash, LibraryId, Locator, SidecarKey};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// The journal of one library, as files.
#[derive(Default)]
pub(crate) struct JournalFiles {
    /// The names of the closed segments. One never changes any more.
    pub sealed: Vec<String>,
    /// The name and the whole records of the segment still written to.
    pub current: Option<(String, Vec<u8>)>,
}

/// What of a library a backup gave back.
#[derive(Clone, Copy)]
pub(crate) enum Copied {
    Original,
    Sidecar,
}

/// The paths of a data directory's own files, for the backup alone.
pub(crate) trait Places {
    fn root(&self) -> &Path;
    fn fence(&self) -> Fence;
    /// A document outside `meta/` that a backup has besides those at the root: its place, and
    /// its content as this process knows it.
    fn keyring(&self) -> Option<(&'static str, Vec<u8>)>;
    /// The folder of the library below `meta/`.
    fn meta_dir(&self, lib: &LibraryId) -> Result<PathBuf>;
    /// Where what waits to become an original lies.
    fn staging_dir(&self, lib: &LibraryId) -> Result<PathBuf>;
    fn original_path(&self, lib: &LibraryId, loc: &Locator) -> Result<PathBuf>;
    fn sidecar_path(&self, lib: &LibraryId, key: &SidecarKey) -> Result<PathBuf>;
    /// The key of the sidecar that lies at `place` below its library's `assets/`.
    fn sidecar_at(&self, place: &str) -> Option<SidecarKey>;
    fn journal_files(&self, lib: &LibraryId) -> Result<JournalFiles>;
    /// The length of the content of a file of `size` bytes.
    fn content_len(&self, size: u64) -> Option<u64>;
    /// Reads what the file at `path` holds, which has the name it had in the data directory.
    fn open_copy(&self, lib: &LibraryId, what: Copied, path: &Path) -> std::io::Result<Box<dyn Read>>;
    /// Tells whether a sidecar, by its place, was that of content purged since, as `purged` counts.
    fn was_purged<'a>(&self, lib: &LibraryId, purged: &'a [(ContentHash, u32)]) -> WasPurged<'a>;
}

pub(crate) type WasPurged<'a> = Box<dyn Fn(&str) -> bool + 'a>;

/// The hash in a file name fotela chose: `20190612-083100-ab12cd34.heic.json`
/// or `7f3a9c0e11d2.png.json`.
fn hash_prefix(place: &str) -> Option<&str> {
    let name = place.rsplit('/').next()?;
    let stem = name.split('.').next()?;
    let hash = stem.rsplit('-').next()?;
    (hash.len() >= 8 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hash)
}

impl Places for PlainStore {
    fn root(&self) -> &Path {
        self.root()
    }

    fn fence(&self) -> Fence {
        self.fence()
    }

    fn keyring(&self) -> Option<(&'static str, Vec<u8>)> {
        None
    }

    fn meta_dir(&self, lib: &LibraryId) -> Result<PathBuf> {
        self.meta(lib)
    }

    fn staging_dir(&self, lib: &LibraryId) -> Result<PathBuf> {
        Ok(self.originals(lib)?.join(STAGING))
    }

    fn original_path(&self, lib: &LibraryId, loc: &Locator) -> Result<PathBuf> {
        self.blob_path(lib, loc)
    }

    fn sidecar_path(&self, lib: &LibraryId, key: &SidecarKey) -> Result<PathBuf> {
        self.sidecar_path(lib, key)
    }

    fn sidecar_at(&self, place: &str) -> Option<SidecarKey> {
        Some(SidecarKey::from_raw(place))
    }

    fn journal_files(&self, lib: &LibraryId) -> Result<JournalFiles> {
        self.journal_files(lib)
    }

    fn content_len(&self, size: u64) -> Option<u64> {
        Some(size)
    }

    fn open_copy(&self, _lib: &LibraryId, _what: Copied, path: &Path) -> std::io::Result<Box<dyn Read>> {
        Ok(Box::new(fs::File::open(path)?))
    }

    fn was_purged<'a>(&self, _lib: &LibraryId, purged: &'a [(ContentHash, u32)]) -> WasPurged<'a> {
        Box::new(|place| {
            hash_prefix(place).is_some_and(|prefix| purged.iter().any(|(hash, _)| hash.as_str().starts_with(prefix)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_of_the_hash_is_read_from_a_sidecars_name() {
        for (key, want) in [
            ("2019/06/20190612-083100-ab12cd34.heic.json", Some("ab12cd34")),
            ("undated/7f3a9c0e11d2.png.json", Some("7f3a9c0e11d2")),
            ("2019/06/short.jpg.json", None),
            ("x.json", None),
        ] {
            assert_eq!(hash_prefix(key), want, "{key}");
        }
    }
}

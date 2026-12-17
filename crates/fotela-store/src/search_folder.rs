//! `db/models/` in the cache folder: the search packs the helper installs
//! there, one folder each, and `settings.json`, the search settings an
//! administrator chose. A cache, like the index: not truth, not backed up;
//! lost, the packs are installed again and the settings fall back to their
//! defaults.

use crate::Result;
use crate::fsutil::{atomic_write_private, read_optional};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct SearchFolder {
    dir: PathBuf,
    flush: bool,
}

impl SearchFolder {
    /// The folder `<cache_dir>/db/models/`.
    pub fn in_cache(cache_dir: &Path, flush: bool) -> Self {
        Self {
            dir: cache_dir.join("db").join("models"),
            flush,
        }
    }

    /// The folder the search helper installs packs into and loads them from:
    /// given to the helper as its `--models`, and read only by it.
    pub fn for_helper(&self) -> &Path {
        &self.dir
    }

    /// The bytes of `settings.json`; `None` when it does not exist.
    pub fn read_settings(&self) -> Result<Option<Vec<u8>>> {
        read_optional(&self.dir.join("settings.json"))
    }

    /// Replace `settings.json` whole with `bytes` (readable by its owner
    /// only: it may hold a remote helper's token), creating the folder if
    /// needed.
    pub fn replace_settings(&self, bytes: &[u8]) -> Result<()> {
        atomic_write_private(&self.dir.join("settings.json"), bytes, self.flush)
    }
}

/// The path is never shown: `{:?}` prints `SearchFolder`.
impl std::fmt::Debug for SearchFolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SearchFolder")
    }
}

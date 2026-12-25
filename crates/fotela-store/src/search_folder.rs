//! `db/models/` in the cache folder: the search packs the helper installs
//! there, one folder each, and `settings.json`, the search settings an
//! administrator chose. A cache, like the index: not truth, not backed up;
//! lost, the packs are installed again and the settings fall back to their
//! defaults.

use crate::Result;
use crate::sealed::{Keys, read_cache_doc, write_cache_doc};
use fotela_seal::Scope;
use std::path::{Path, PathBuf};

/// The name the settings are sealed under: their place in the cache folder.
const SETTINGS: &str = "db/models/settings.json";

#[derive(Clone)]
pub struct SearchFolder {
    dir: PathBuf,
    flush: bool,
    seal: Option<Scope>,
}

impl SearchFolder {
    /// The folder `<cache_dir>/db/models/`.
    pub fn in_cache(cache_dir: &Path, flush: bool) -> Self {
        Self {
            dir: cache_dir.join("db").join("models"),
            flush,
            seal: None,
        }
    }

    /// The settings sealed under the system key, in an encrypted data directory. The packs are the
    /// same for everybody and stay as they are.
    pub fn sealed(mut self, keys: &Keys) -> Self {
        self.seal = Some(keys.system().clone());
        self
    }

    /// The folder the search helper installs packs into and loads them from:
    /// given to the helper as its `--models`, and read only by it.
    pub fn for_helper(&self) -> &Path {
        &self.dir
    }

    /// The bytes of `settings.json`; `None` when it does not exist, or does not open.
    pub fn read_settings(&self) -> Result<Option<Vec<u8>>> {
        read_cache_doc(&self.dir.join("settings.json"), self.seal.as_ref(), SETTINGS)
    }

    /// Replace `settings.json` whole with `bytes` (readable by its owner
    /// only: it may hold a remote helper's token), creating the folder if
    /// needed.
    pub fn replace_settings(&self, bytes: &[u8]) -> Result<()> {
        let path = self.dir.join("settings.json");
        write_cache_doc(&path, self.seal.as_ref(), SETTINGS, bytes, self.flush)
    }
}

/// The path is never shown: `{:?}` prints `SearchFolder`.
impl std::fmt::Debug for SearchFolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SearchFolder")
    }
}

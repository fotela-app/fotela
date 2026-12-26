//! `db/sessions.json` in the cache folder: the sessions `serve` keeps across a restart.
//! A cache, like the index: not truth, not backed up; losing it signs everyone out.

use crate::Result;
use crate::sealed::{Keys, read_cache_doc, write_cache_doc};
use fotela_seal::Scope;
use std::path::{Path, PathBuf};

/// Its place in the cache folder, and the name it is sealed under.
const NAME: &str = "db/sessions.json";

#[derive(Clone)]
pub struct SessionsFile {
    path: PathBuf,
    flush: bool,
    seal: Option<Scope>,
}

impl SessionsFile {
    /// The file `<cache_dir>/db/sessions.json`.
    pub fn in_cache(cache_dir: &Path, flush: bool) -> Self {
        Self {
            path: cache_dir.join(NAME),
            flush,
            seal: None,
        }
    }

    /// Sealed under the system key, in an encrypted data directory.
    pub fn sealed(mut self, keys: &Keys) -> Self {
        self.seal = Some(keys.system().clone());
        self
    }

    /// Its bytes; `None` when it does not exist, or does not open: it is a cache.
    pub fn read(&self) -> Result<Option<Vec<u8>>> {
        read_cache_doc(&self.path, self.seal.as_ref(), NAME)
    }

    /// Replace it whole with `bytes` (readable by its owner only), creating `db/` if needed.
    /// A reader sees the old content or the new, never a mixture.
    pub fn replace(&self, bytes: &[u8]) -> Result<()> {
        write_cache_doc(&self.path, self.seal.as_ref(), NAME, bytes, self.flush)
    }
}

/// The path is never shown: `{:?}` prints `SessionsFile`.
impl std::fmt::Debug for SessionsFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionsFile")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_does_not_exist_reads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let file = SessionsFile::in_cache(dir.path(), false);
        assert_eq!(file.read().unwrap(), None);
    }

    #[test]
    fn what_is_replaced_is_read_back_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let file = SessionsFile::in_cache(dir.path(), false);
        file.replace(b"{\"sessions\":[]}").unwrap();
        assert_eq!(file.read().unwrap().as_deref(), Some(&b"{\"sessions\":[]}"[..]));
        file.replace(b"second\n").unwrap();
        assert_eq!(file.read().unwrap().as_deref(), Some(&b"second\n"[..]));
    }

    #[test]
    fn replacing_creates_the_db_folder() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("not-yet");
        let file = SessionsFile::in_cache(&cache, true);
        assert!(!cache.join("db").exists());
        file.replace(b"x").unwrap();
        assert!(cache.join("db").join("sessions.json").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = SessionsFile::in_cache(dir.path(), false);
        file.replace(b"secret").unwrap();
        let mode = std::fs::metadata(dir.path().join("db").join("sessions.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn the_debug_print_holds_no_path() {
        let dir = tempfile::tempdir().unwrap();
        let file = SessionsFile::in_cache(dir.path(), false);
        let shown = format!("{file:?}");
        assert_eq!(shown, "SessionsFile");
        assert!(!shown.contains(&*dir.path().to_string_lossy()));
        assert!(!shown.contains("sessions.json"));
    }
}

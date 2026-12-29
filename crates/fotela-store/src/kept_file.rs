//! What `serve` keeps across a restart in small files beside the index: `db/sessions.json`, the
//! sessions, and `db/moving.json`, the import from another service.
//! A cache, like the index: not truth, not backed up; losing it signs everyone out.

use crate::Result;
use crate::sealed::{Keys, read_cache_doc, write_cache_doc};
use fotela_seal::Scope;
use std::path::{Path, PathBuf};

/// Their places in the cache folder, and the names they are sealed under.
const SESSIONS: &str = "db/sessions.json";
const MOVING: &str = "db/moving.json";

#[derive(Clone)]
pub struct KeptFile {
    path: PathBuf,
    name: &'static str,
    flush: bool,
    seal: Option<Scope>,
}

impl KeptFile {
    /// The file `<cache_dir>/db/sessions.json`.
    pub fn sessions(cache_dir: &Path, flush: bool) -> Self {
        Self::named(cache_dir, SESSIONS, flush)
    }

    /// The file `<cache_dir>/db/moving.json`.
    pub fn moving(cache_dir: &Path, flush: bool) -> Self {
        Self::named(cache_dir, MOVING, flush)
    }

    fn named(cache_dir: &Path, name: &'static str, flush: bool) -> Self {
        Self {
            path: cache_dir.join(name),
            name,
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
        read_cache_doc(&self.path, self.seal.as_ref(), self.name)
    }

    /// Replace it whole with `bytes` (readable by its owner only), creating `db/` if needed.
    /// A reader sees the old content or the new, never a mixture.
    pub fn replace(&self, bytes: &[u8]) -> Result<()> {
        write_cache_doc(&self.path, self.seal.as_ref(), self.name, bytes, self.flush)
    }
}

/// The path is never shown: `{:?}` prints `KeptFile`.
impl std::fmt::Debug for KeptFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeptFile")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_does_not_exist_reads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let file = KeptFile::sessions(dir.path(), false);
        assert_eq!(file.read().unwrap(), None);
    }

    #[test]
    fn what_is_replaced_is_read_back_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let file = KeptFile::sessions(dir.path(), false);
        file.replace(b"{\"sessions\":[]}").unwrap();
        assert_eq!(file.read().unwrap().as_deref(), Some(&b"{\"sessions\":[]}"[..]));
        file.replace(b"second\n").unwrap();
        assert_eq!(file.read().unwrap().as_deref(), Some(&b"second\n"[..]));
    }

    #[test]
    fn the_two_files_are_apart() {
        let dir = tempfile::tempdir().unwrap();
        KeptFile::sessions(dir.path(), false).replace(b"one").unwrap();
        assert_eq!(KeptFile::moving(dir.path(), false).read().unwrap(), None);
        KeptFile::moving(dir.path(), false).replace(b"two").unwrap();
        assert_eq!(
            KeptFile::sessions(dir.path(), false).read().unwrap().as_deref(),
            Some(&b"one"[..])
        );
    }

    #[test]
    fn replacing_creates_the_db_folder() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("not-yet");
        let file = KeptFile::sessions(&cache, true);
        assert!(!cache.join("db").exists());
        file.replace(b"x").unwrap();
        assert!(cache.join("db").join("sessions.json").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = KeptFile::sessions(dir.path(), false);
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
        let file = KeptFile::sessions(dir.path(), false);
        let shown = format!("{file:?}");
        assert_eq!(shown, "KeptFile");
        assert!(!shown.contains(&*dir.path().to_string_lossy()));
        assert!(!shown.contains("sessions.json"));
    }
}

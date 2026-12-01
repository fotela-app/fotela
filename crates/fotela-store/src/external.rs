//! External store: a folder that belongs to the user, listed and read but never
//! written. A library over it indexes photos where they already are.

use crate::fsutil::io_err;
use crate::{BlobRead, BlobStat, BlobStore, Capabilities, Committed, NameHint, Result, Staged, StoreError};
use fotela_protocol::{LibraryId, Locator};
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::PathBuf;

const LOCATOR_PREFIX: &str = "x:1:";

/// One file found under an external library's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalEntry {
    pub locator: Locator,
    /// The file's own name (last path component).
    pub name: String,
    pub len: u64,
    /// Modification time in nanoseconds since the Unix epoch; `None` when the
    /// file system does not give one or it is before 1970.
    pub modified_ns: Option<i64>,
}

/// The originals of one external library: a folder that belongs to the user.
/// Reads only. Nothing under the folder is ever created, changed, renamed or removed.
pub struct ExternalStore {
    lib: LibraryId,
    root: PathBuf,
}

/// A name that is not UTF-8 is not hidden: it is reported, not skipped.
fn hidden(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_some_and(|s| s.starts_with('.'))
}

impl ExternalStore {
    /// Touches nothing on disk; the folder may be absent (an unmounted disk).
    pub fn new(lib: LibraryId, root: impl Into<PathBuf>) -> Self {
        Self { lib, root: root.into() }
    }

    pub(crate) fn root(&self) -> &std::path::Path {
        &self.root
    }

    pub fn library(&self) -> &LibraryId {
        &self.lib
    }

    /// Whether the folder is a directory that can be listed right now.
    pub fn online(&self) -> bool {
        fs::read_dir(&self.root).is_ok()
    }

    /// Every regular file under the folder, in a stable order (the walk sorted by file name).
    pub fn entries(&self) -> Result<Box<dyn Iterator<Item = Result<ExternalEntry>> + '_>> {
        fs::read_dir(&self.root).map_err(io_err(&self.root))?;
        let root = self.root.clone();
        let walker = walkdir::WalkDir::new(&self.root)
            .min_depth(1)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| !hidden(e.file_name()));
        let iter = walker.filter_map(move |entry| {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    let path = e.path().unwrap_or(&root).to_owned();
                    return Some(Err(StoreError::Io { path, source: e.into() }));
                }
            };
            if !entry.file_type().is_file() {
                return None;
            }
            let rel = entry.path().strip_prefix(&root).expect("walked below root");
            let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
            let Some(parts) = parts else {
                return Some(Err(StoreError::Other(format!(
                    "non-UTF-8 file name under the external folder: {}",
                    entry.path().display()
                ))));
            };
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(e) => {
                    return Some(Err(StoreError::Io {
                        path: entry.path().to_owned(),
                        source: e.into(),
                    }));
                }
            };
            let modified_ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|d| i64::try_from(d.as_nanos()).ok());
            Some(Ok(ExternalEntry {
                locator: Locator::from_raw(format!("{LOCATOR_PREFIX}{}", parts.join("/"))),
                name: parts.last().expect("a file has a name").to_string(),
                len: meta.len(),
                modified_ns,
            }))
        });
        Ok(Box::new(iter))
    }

    fn check(&self, lib: &LibraryId) -> Result<()> {
        if *lib == self.lib {
            Ok(())
        } else {
            Err(StoreError::UnknownLibrary(lib.to_string()))
        }
    }

    pub(crate) fn blob_path(&self, lib: &LibraryId, loc: &Locator) -> Result<PathBuf> {
        self.check(lib)?;
        let bad = || StoreError::BadKey(loc.to_string());
        let rel = loc.as_str().strip_prefix(LOCATOR_PREFIX).ok_or_else(bad)?;
        // Not `safe_join`: that one is for names fotela chose and refuses
        // `:` and `\`, which a file of the user's may well have in its name
        // where the file system allows them. Where it does not (Windows),
        // they could name another drive or folder, so they are refused.
        let mut path = self.root.clone();
        for part in rel.split('/') {
            let escapes = cfg!(windows) && part.contains(['\\', ':']);
            if part.is_empty() || part.starts_with('.') || part.contains('\0') || escapes {
                return Err(bad());
            }
            path.push(part);
        }
        Ok(path)
    }
}

fn refused<T>(what: &'static str) -> Result<T> {
    Err(StoreError::Unsupported(what))
}

impl BlobStore for ExternalStore {
    fn stage(&self, _lib: &LibraryId, _src: &mut dyn Read) -> Result<Staged> {
        refused("writing to an external library")
    }

    fn open_staged(&self, _staged: &Staged) -> Result<Box<dyn BlobRead>> {
        refused("writing to an external library")
    }

    fn sync_staged(&self, _staged: &[&Staged]) -> Result<()> {
        refused("writing to an external library")
    }

    fn commit(&self, _lib: &LibraryId, _staged: Staged, _name: &NameHint) -> Result<Committed> {
        refused("writing to an external library")
    }

    fn restore(&self, _lib: &LibraryId, _staged: Staged, _loc: &Locator) -> Result<()> {
        refused("writing to an external library")
    }

    fn discard(&self, staged: Staged) -> Result<()> {
        drop(staged);
        Ok(())
    }

    fn open(&self, lib: &LibraryId, loc: &Locator) -> Result<Box<dyn BlobRead>> {
        let path = self.blob_path(lib, loc)?;
        Ok(Box::new(File::open(&path).map_err(io_err(&path))?))
    }

    fn stat(&self, lib: &LibraryId, loc: &Locator) -> Result<Option<BlobStat>> {
        let path = self.blob_path(lib, loc)?;
        match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() => Ok(Some(BlobStat { len: m.len() })),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_err(&path)(e)),
        }
    }

    fn delete(&self, _lib: &LibraryId, _loc: &Locator) -> Result<()> {
        refused("deleting from an external library")
    }

    fn list(&self, lib: &LibraryId) -> Result<Box<dyn Iterator<Item = Result<Locator>> + '_>> {
        self.check(lib)?;
        Ok(Box::new(self.entries()?.map(|e| e.map(|e| e.locator))))
    }

    fn sync_dirs(&self, _lib: &LibraryId) -> Result<()> {
        Ok(())
    }

    fn clear_staging(&self, _lib: &LibraryId) -> Result<()> {
        Ok(())
    }

    fn capabilities(&self, _lib: &LibraryId) -> Capabilities {
        Capabilities {
            writable: false,
            deletable: false,
        }
    }
}

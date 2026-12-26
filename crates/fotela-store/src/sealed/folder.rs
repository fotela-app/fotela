//! Files named by a keyed hash, in one folder of the local disk.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::fsutil::{io_err, remove_optional, sync_dir};
use crate::{Result, StoreError};

/// Knows names and bytes, and nothing of photos or keys. A name can stand for one content only.
#[derive(Clone)]
pub(super) struct Folder {
    root: PathBuf,
    /// Folders whose entries changed since the last [`sync`](Self::sync).
    dirty: Arc<Mutex<BTreeSet<PathBuf>>>,
}

impl Folder {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            dirty: Arc::default(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>/<first two characters>/<name>`.
    pub fn path(&self, name: &str) -> Result<PathBuf> {
        let valid = name.len() == 64 && name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !valid {
            return Err(StoreError::BadKey(name.to_owned()));
        }
        Ok(self.root.join(&name[..2]).join(name))
    }

    /// Moves `file`, whose content is flushed, to `name`, in place of what is there.
    pub fn put(&self, name: &str, file: &Path) -> Result<()> {
        let path = self.path(name)?;
        let dir = path.parent().expect("a folder of names");
        fs::create_dir_all(dir).map_err(io_err(dir))?;
        fs::rename(file, &path).map_err(io_err(&path))?;
        self.changed(dir);
        Ok(())
    }

    pub fn open(&self, name: &str) -> Result<File> {
        let path = self.path(name)?;
        File::open(&path).map_err(io_err(&path))
    }

    /// How long the file is, sealed as it lies there.
    pub fn len(&self, name: &str) -> Result<Option<u64>> {
        let path = self.path(name)?;
        match fs::symlink_metadata(&path) {
            Ok(m) => Ok(m.is_file().then_some(m.len())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_err(&path)(e)),
        }
    }

    pub fn delete(&self, name: &str) -> Result<bool> {
        let path = self.path(name)?;
        let gone = remove_optional(&path)?;
        if gone {
            self.changed(path.parent().expect("a folder of names"));
        }
        Ok(gone)
    }

    /// Every name, sorted.
    pub fn list(&self) -> Result<impl Iterator<Item = Result<String>> + 'static> {
        let this = self.clone();
        let shards = names(&self.root, |t| t.is_dir())?;
        let shards = shards.into_iter().filter(|n| n.len() == 2);
        Ok(
            shards.flat_map(move |shard| match names(&this.root.join(shard), |t| t.is_file()) {
                Ok(names) => names.into_iter().filter(|n| this.path(n).is_ok()).map(Ok).collect(),
                Err(e) => vec![Err(e)],
            }),
        )
    }

    /// Has the next [`sync`](Self::sync) flush the entries of `dir`, a folder in this one.
    pub fn changed(&self, dir: &Path) {
        // The folder may be new itself, which its parent has to remember.
        self.dirty.lock().unwrap().extend([self.root.clone(), dir.to_owned()]);
    }

    /// Flushes the entries that were made or removed since the last call.
    pub fn sync(&self, flush: bool) -> Result<()> {
        let dirty = std::mem::take(&mut *self.dirty.lock().unwrap());
        // The deepest first, so that a parent is flushed after what it names.
        for dir in dirty.iter().rev().filter(|_| flush) {
            sync_dir(dir)?;
        }
        Ok(())
    }
}

/// The names in `dir` of the entries of one type, sorted; none when it is not there.
pub(super) fn names(dir: &Path, wanted: impl Fn(fs::FileType) -> bool) -> Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err(dir)(e)),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io_err(dir))?;
        if wanted(entry.file_type().map_err(io_err(dir))?)
            && let Some(name) = entry.file_name().to_str()
        {
            out.push(name.to_owned());
        }
    }
    out.sort();
    Ok(out)
}

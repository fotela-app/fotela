//! Taking a file out of a watched folder that has the delete-after-import
//! switch, once it is proven to be in the library.
//!
//! This is the only code in fotela that deletes outside the data directory,
//! so it proves each step instead of trusting what happened a moment ago:
//! the library holds a blob with the file's hash, that blob read back in
//! full still has that hash, and the file in the folder is still the one
//! that was listed. Anything else leaves the file where it is.

use crate::watch::Entry;
use crate::{Instance, Result, failpoint};
use fotela_index as index;
use fotela_protocol::{ContentHash, LibraryId};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Why a file whose content is in the trash is kept.
pub(crate) const IN_TRASH: &str = "the library has this in the trash; the file stays until it is restored or deleted by hand";

/// What happened to one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Removal {
    /// It is gone from the folder; the library holds its bytes.
    Removed,
    /// It is not the file that was listed any more (other size or time,
    /// gone, or no longer a regular file). Left alone, to be looked at again.
    Changed,
    /// It stays, and why.
    Kept(String),
}

/// Remove `files` from the watched folder `dir`, each only if it is safe.
///
/// A file is given as the listing entry it was imported from and the hash
/// its content was staged with. One [`Removal`] comes back per file, in
/// order. An `Err` is a failure of the index, never of the folder.
pub fn remove_sources(inst: &Instance, lib: &LibraryId, dir: &Path, files: &[(Entry, ContentHash)]) -> Result<Vec<Removal>> {
    if !files.is_empty() {
        failpoint::hit("watch.before_delete");
    }
    let mut out = Vec::with_capacity(files.len());
    for (entry, hash) in files {
        out.push(remove_one(inst, lib, dir, entry, hash)?);
    }
    Ok(out)
}

fn remove_one(inst: &Instance, lib: &LibraryId, dir: &Path, entry: &Entry, hash: &ContentHash) -> Result<Removal> {
    // 1. The library has a blob with this content.
    let Some(row) = index::find_blob(inst.index().conn(), lib, hash)? else {
        return Ok(Removal::Kept("the library does not hold this file".into()));
    };
    // ... and not only until the trash is emptied.
    if index::trashed_with(inst.index().conn(), lib, hash)?.is_some() {
        return Ok(Removal::Kept(IN_TRASH.into()));
    }
    // 2. That blob, read back in full, is this content.
    if !stored_matches(inst, lib, &row.locator, hash) {
        return Ok(Removal::Kept("the stored original does not match".into()));
    }
    // 3. The file in the folder is still the one that was listed. A
    // symbolic link is never followed and never removed.
    let Some(source) = confined_source(dir, &entry.path) else {
        return Ok(Removal::Changed);
    };
    let unchanged = std::fs::symlink_metadata(&source).is_ok_and(|meta| {
        meta.file_type().is_file()
            && meta.len() == entry.size
            && crate::watch::modified_ns(&meta).is_ok_and(|ns| ns == entry.modified_ns)
    });
    if !unchanged {
        return Ok(Removal::Changed);
    }
    // ... and still has the bytes that were imported: an edit can keep both
    // the size and the time.
    let same_bytes = std::fs::File::open(&source).is_ok_and(|file| reads_as(file, hash));
    if !same_bytes {
        return Ok(Removal::Changed);
    }
    // 4. Only now, and only while this process may still write: once its
    // lease is lost another process may be importing the same folder.
    if inst.fence().check().is_err() {
        return Ok(Removal::Kept(
            "skipped: this process lost its lease on the data directory (or is stopping)".into(),
        ));
    }
    match std::fs::remove_file(&source) {
        Ok(()) => Ok(Removal::Removed),
        Err(e) => Ok(Removal::Kept(format!("could not be removed: {e}"))),
    }
}

/// Whether the blob at `locator` can be read to its end and hashes to `hash`.
fn stored_matches(inst: &Instance, lib: &LibraryId, locator: &fotela_protocol::Locator, hash: &ContentHash) -> bool {
    let Ok(reader) = inst.blobs().open(lib, locator) else {
        return false;
    };
    reads_as(reader, hash)
}

/// Whether `reader` can be read to its end and what it gives hashes to `hash`.
fn reads_as(mut reader: impl Read, hash: &ContentHash) -> bool {
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&buf[..n]);
            }
            Err(_) => return false,
        }
    }
    hasher.finalize().to_hex().as_str() == hash.as_str()
}

/// The path of `relative` under `dir`, only if every component is a plain
/// name and every folder on the way is a real folder (not a link out of
/// `dir`). Otherwise the entry cannot be the file that was listed.
fn confined_source(dir: &Path, relative: &str) -> Option<PathBuf> {
    let mut path = dir.to_owned();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        let mut components = Path::new(part).components();
        let plain = matches!(components.next(), Some(std::path::Component::Normal(_))) && components.next().is_none();
        if !plain {
            return None;
        }
        path.push(part);
        if parts.peek().is_some() && !std::fs::symlink_metadata(&path).ok()?.file_type().is_dir() {
            return None;
        }
    }
    Some(path)
}

/// `dir` joined with a relative path whose components are separated by `/`.
pub(crate) fn source_path(dir: &Path, relative: &str) -> PathBuf {
    let mut path = dir.to_owned();
    path.extend(relative.split('/'));
    path
}

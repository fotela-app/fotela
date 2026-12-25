//! The folder of a library's derived files: `<kind>/<first two characters>/<name>`. What a name is
//! made from is the store's.

use crate::Result;
use crate::fsutil::{folders, io_err, remove_optional};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

/// The kinds that begin with `prefix` and how many entries each has.
pub(crate) fn kinds(root: &Path, prefix: &str) -> Result<Vec<(String, u64)>> {
    let mut kinds = Vec::new();
    for kind in folders(root)? {
        let Some(name) = (kind.file_name().and_then(|n| n.to_str())).filter(|n| n.starts_with(prefix)) else {
            continue;
        };
        let mut entries = 0;
        for shard in folders(&kind)? {
            entries += fs::read_dir(&shard).map_err(io_err(&shard))?.count() as u64;
        }
        if entries > 0 {
            kinds.push((name.to_owned(), entries));
        }
    }
    Ok(kinds)
}

/// Removes one photo's entry of every kind, `name` giving its name in each. `killed` is what came
/// of removing the photo's search vectors, which go with them, also one appended while it is
/// purged: the caller's check after writing ends here too.
pub(crate) fn remove(root: &Path, killed: Result<u32>, name: impl Fn(&str) -> String) -> Result<u32> {
    let kinds = match fs::read_dir(root) {
        Ok(kinds) => kinds,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(io_err(root)(e)),
    };
    // What is at `path` itself: a symbolic link is never followed.
    let kind_of = |path: &Path| match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta.file_type())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_err(path)(e)),
    };
    let (mut removed, mut failed) = match killed {
        Ok(killed) => (killed, None),
        Err(e) => (0, Some(e)),
    };
    for kind in kinds {
        let folder = kind.map_err(io_err(root))?.path();
        let Some(name) = folder.file_name().and_then(|n| n.to_str()).map(&name) else {
            continue;
        };
        let dir = folder.join(&name[..2]);
        let one = || -> Result<bool> {
            for folder in [dir.parent().expect("a kind folder"), &dir] {
                if !kind_of(folder)?.is_some_and(|t| t.is_dir()) {
                    return Ok(false);
                }
            }
            let path = dir.join(&name);
            // Nothing is flushed: this is a cache.
            Ok(kind_of(&path)?.is_some_and(|t| t.is_file()) && remove_optional(&path)?)
        };
        match one() {
            Ok(gone) => removed += u32::from(gone),
            // One that cannot be removed does not keep the others.
            Err(e) => failed = failed.or(Some(e)),
        }
    }
    failed.map_or(Ok(removed), Err)
}

/// Removes every entry of the kinds that begin with `prefix`.
pub(crate) fn remove_kinds(root: &Path, prefix: &str) -> Result<u32> {
    let mut removed = 0;
    for kind in folders(root)? {
        if !kind
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(prefix))
        {
            continue;
        }
        for shard in folders(&kind)? {
            for entry in fs::read_dir(&shard).map_err(io_err(&shard))? {
                let entry = entry.map_err(io_err(&shard))?;
                if entry.file_type().map_err(io_err(&shard))?.is_file() && remove_optional(&entry.path())? {
                    removed += 1;
                }
            }
            // Left when something other than an entry is in it.
            let _ = fs::remove_dir(&shard);
        }
        let _ = fs::remove_dir(&kind);
    }
    Ok(removed)
}

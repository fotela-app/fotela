//! Where a decoder that wants a file gets one: a folder of its own that is removed with everything
//! in it, in the system's temporary folder or in the one the process was told to use.

use crate::source::Source;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tempfile::TempDir;

static FOLDER: OnceLock<PathBuf> = OnceLock::new();

/// From now on photos and videos are written out for their decoders in `folder` only. For an
/// encrypted library, where they must not reach a disk. An error when nothing can be written there.
pub fn decode_in(folder: PathBuf) -> io::Result<()> {
    drop(tempfile::Builder::new().prefix("fotela-try-").tempdir_in(&folder)?);
    let set = FOLDER.get_or_init(|| folder.clone());
    match *set == folder {
        true => Ok(()),
        false => Err(io::Error::other(format!("{} is in use already", set.display()))),
    }
}

pub(crate) fn scratch(prefix: &str) -> io::Result<TempDir> {
    let mut builder = tempfile::Builder::new();
    match FOLDER.get() {
        None => builder.prefix(prefix).tempdir(),
        Some(folder) => builder.prefix(prefix).tempdir_in(folder),
    }
}

/// Writes `parts` (offset, length) of an original to `at`, each at its own place in a file of the
/// original's length. What lies between them is a hole, which takes no room.
pub(crate) fn copy_parts<S: Source>(original: &mut S, parts: &[(u64, u64)], at: &Path) -> io::Result<()> {
    let mut file = std::fs::File::create(at)?;
    file.set_len(original.seek(SeekFrom::End(0))?)?;
    for (place, length) in parts {
        original.seek(SeekFrom::Start(*place))?;
        file.seek(SeekFrom::Start(*place))?;
        if io::copy(&mut original.by_ref().take(*length), &mut file)? != *length {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
    }
    Ok(())
}

/// Puts an original at `at` for a decoder: a link to it when it may be read where it lies, or else a
/// copy.
pub(crate) fn hand_over<S: Source>(original: &mut S, at: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(file) = original.file() {
        return std::os::unix::fs::symlink(file, at);
    }
    io::copy(original, &mut std::fs::File::create(at)?).map(drop)
}

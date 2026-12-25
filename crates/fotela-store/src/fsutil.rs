//! Small file-system helpers shared by the plaintext store.

use crate::{Result, StoreError, UPLOAD_PREFIX};
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) const TMP_PREFIX: &str = ".tmp-";

pub(crate) fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> StoreError + '_ {
    move |source| StoreError::Io {
        path: path.to_owned(),
        source,
    }
}

/// The file's own name, of a file fotela named.
pub(crate) fn name_of(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).expect("a name fotela chose")
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A name that no other call in this process, and no other live process,
/// will pick.
pub(crate) fn unique_name(prefix: &str) -> String {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("{prefix}{}-{n}-{nanos:09}", std::process::id())
}

/// Flush a directory's entries. `File::sync_all` is a full flush on macOS
/// (`F_FULLFSYNC`) and `fsync` elsewhere. Windows cannot sync a directory;
/// the weaker guarantee there is documented in design doc §6.2.
pub(crate) fn sync_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        File::open(dir).and_then(|f| f.sync_all()).map_err(io_err(dir))?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

/// `create_dir_all`, and with `flush` also make the new directories
/// themselves durable: each one is an entry in its parent, and that parent
/// has to be flushed for the entry to survive a power loss.
pub(crate) fn create_dirs(dir: &Path, flush: bool) -> Result<()> {
    let mut missing = Vec::new();
    let mut cur = Some(dir);
    while let Some(d) = cur {
        if d.as_os_str().is_empty() || d.exists() {
            break;
        }
        missing.push(d);
        cur = d.parent();
    }
    if missing.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(io_err(dir))?;
    if flush {
        for created in missing {
            if let Some(parent) = created.parent().filter(|p| !p.as_os_str().is_empty()) {
                sync_dir(parent)?;
            }
        }
    }
    Ok(())
}

/// Write `bytes` to `path` so that a reader sees either the old content or
/// the new, never a mixture: temp file, fsync, rename, fsync the directory.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8], flush: bool) -> Result<()> {
    write_new(path, bytes, flush, false)
}

/// Like [`atomic_write`]; on Unix the file is readable by its owner only, from
/// the moment it exists.
pub(crate) fn atomic_write_private(path: &Path, bytes: &[u8], flush: bool) -> Result<()> {
    write_new(path, bytes, flush, true)
}

fn write_new(path: &Path, bytes: &[u8], flush: bool, private: bool) -> Result<()> {
    let dir = path.parent().expect("atomic_write target has a parent");
    create_dirs(dir, flush)?;
    let tmp = dir.join(unique_name(TMP_PREFIX));
    let result = (|| {
        let mut options = File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        #[cfg(not(unix))]
        let _ = private;
        let mut f = options.open(&tmp).map_err(io_err(&tmp))?;
        f.write_all(bytes).map_err(io_err(&tmp))?;
        if flush {
            f.sync_all().map_err(io_err(&tmp))?;
        }
        drop(f);
        fs::rename(&tmp, path).map_err(io_err(path))?;
        if flush { sync_dir(dir) } else { Ok(()) }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub(crate) fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_err(path)(e)),
    }
}

pub(crate) fn remove_optional(path: &Path) -> Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_err(path)(e)),
    }
}

/// Turn a `/`-separated relative key into a path below `base`, refusing
/// anything that could escape it.
pub(crate) fn safe_join(base: &Path, rel: &str) -> Result<std::path::PathBuf> {
    let bad = || StoreError::BadKey(rel.to_owned());
    if rel.is_empty() {
        return Err(bad());
    }
    let mut out = base.to_owned();
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains(['\\', '\0', ':']) {
            return Err(bad());
        }
        out.push(part);
    }
    Ok(out)
}

/// Move `from` to `to` without replacing an existing file.
/// Returns `false` if `to` already exists.
pub(crate) fn link_no_replace(from: &Path, to: &Path) -> Result<bool> {
    match fs::hard_link(from, to) {
        Ok(()) => {
            fs::remove_file(from).map_err(io_err(from))?;
            Ok(true)
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(_) => {
            // File systems without hard links (exFAT, some network
            // shares). There is a single writer, so check-then-rename is
            // not racing anyone.
            if to.symlink_metadata().is_ok() {
                return Ok(false);
            }
            fs::rename(from, to).map_err(io_err(to))?;
            Ok(true)
        }
    }
}

/// Clears what interrupted writes left in a staging folder.
pub(crate) fn clear_staging(dir: &Path) -> Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_err(dir)(e)),
    };
    for entry in entries {
        let entry = entry.map_err(io_err(dir))?;
        let path = entry.path();
        // An upload still arriving (or finished and waiting) survives a restart.
        let is_upload = entry.file_name().to_str().is_some_and(|n| n.starts_with(UPLOAD_PREFIX))
            && entry.file_type().map_err(io_err(&path))?.is_file();
        if !is_upload {
            remove_optional(&path)?;
        }
    }
    Ok(())
}

/// The files directly inside `dir`, each as `<folder>/<file>`, sorted; hidden ones left out.
pub(crate) fn list_folder(dir: &Path, folder: &str) -> Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err(dir)(e)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io_err(dir))?;
        let file_type = entry.file_type().map_err(io_err(dir))?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with('.') || !file_type.is_file() {
            continue;
        }
        names.push(format!("{folder}/{name}"));
    }
    names.sort();
    Ok(names)
}

/// The folders in `dir` that are folders themselves: a symbolic link is never followed, and
/// anything else is left where it is. None when `dir` is not there.
pub(crate) fn folders(dir: &Path) -> Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err(dir)(e)),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io_err(dir))?;
        if entry.file_type().map_err(io_err(dir))?.is_dir() {
            out.push(entry.path());
        }
    }
    Ok(out)
}

/// Removes what interrupted atomic writes left, anywhere under `meta`.
pub(crate) fn remove_unfinished(meta: &Path) -> Result<()> {
    for entry in walkdir::WalkDir::new(meta).into_iter().filter_map(|e| e.ok()) {
        if entry.file_type().is_file() && entry.file_name().to_str().is_some_and(|n| n.starts_with(TMP_PREFIX)) {
            remove_optional(entry.path())?;
        }
    }
    Ok(())
}

/// Whether `kind` may be the name of a kind of derived file.
pub(crate) fn valid_kind(kind: &str) -> bool {
    (1..=32).contains(&kind.len())
        && kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

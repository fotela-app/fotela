//! A check that a directory supports what the store relies on: create-new,
//! file fsync, rename over an existing file and directory fsync.

use crate::fsutil::unique_name;
use crate::{Result, StoreError};
use std::fmt;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FsChecks {
    /// A directory that cannot be flushed is a warning.
    #[default]
    Warn,
    /// A directory that cannot be flushed is an error.
    Strict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeCheck {
    CreateNew,
    FileSync,
    RenameOver,
    DirSync,
}

impl fmt::Display for ProbeCheck {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ProbeCheck::CreateNew => "create a new file",
            ProbeCheck::FileSync => "flush a file",
            ProbeCheck::RenameOver => "rename over an existing file",
            ProbeCheck::DirSync => "flush a directory",
        })
    }
}

/// The operations the probe performs; tests substitute one that fails.
pub trait ProbeOps {
    /// Create `path` with `File::create_new` and write `bytes` to it.
    fn create_new(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()>;
    /// Open, then `sync_all`.
    fn sync_file(&self, path: &Path) -> std::io::Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()>;
    /// Unix: `File::open(dir)?.sync_all()`; elsewhere `Ok(())`.
    fn sync_dir(&self, dir: &Path) -> std::io::Result<()>;
}

pub struct RealOps;

impl ProbeOps for RealOps {
    fn create_new(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let mut f = File::create_new(path)?;
        f.write_all(bytes)
    }
    fn sync_file(&self, path: &Path) -> std::io::Result<()> {
        fs::OpenOptions::new().write(true).open(path)?.sync_all()
    }
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        fs::rename(from, to)
    }
    fn sync_dir(&self, dir: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            File::open(dir)?.sync_all()
        }
        #[cfg(not(unix))]
        {
            let _ = dir;
            Ok(())
        }
    }
}

pub const PROBE_PREFIX: &str = ".fotela-probe-";

fn unsupported(e: &std::io::Error) -> bool {
    e.kind() == ErrorKind::Unsupported || unsupported_errno(e)
}

#[cfg(unix)]
fn unsupported_errno(e: &std::io::Error) -> bool {
    use rustix::io::Errno;
    Errno::from_io_error(e).is_some_and(|errno| errno == Errno::INVAL || errno == Errno::NOTSUP || errno == Errno::OPNOTSUPP)
}

#[cfg(not(unix))]
fn unsupported_errno(_: &std::io::Error) -> bool {
    false
}

/// Check one directory. Returns the warnings to show; an error names the
/// check and the directory.
pub fn probe_dir(dir: &Path, checks: FsChecks, ops: &dyn ProbeOps) -> Result<Vec<String>> {
    // Leftovers of a crashed probe.
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let leftover = entry.file_name().to_str().is_some_and(|n| n.starts_with(PROBE_PREFIX))
                && entry.file_type().is_ok_and(|t| !t.is_dir());
            if leftover {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    let a = dir.join(unique_name(PROBE_PREFIX));
    let b = dir.join(unique_name(PROBE_PREFIX));
    let fail = |check: ProbeCheck, e: std::io::Error| {
        let _ = fs::remove_file(&a);
        let _ = fs::remove_file(&b);
        StoreError::Other(format!(
            "the file system at {} failed the check \"{check}\": {e}",
            dir.display()
        ))
    };
    let mut warnings = Vec::new();

    ops.create_new(&a, b"a").map_err(|e| fail(ProbeCheck::CreateNew, e))?;
    ops.sync_file(&a).map_err(|e| fail(ProbeCheck::FileSync, e))?;
    ops.create_new(&b, b"b").map_err(|e| fail(ProbeCheck::CreateNew, e))?;
    ops.rename(&b, &a).map_err(|e| fail(ProbeCheck::RenameOver, e))?;
    if let Err(e) = ops.sync_dir(dir) {
        if unsupported(&e) && checks == FsChecks::Warn {
            warnings.push(format!(
                "{}: flushing a directory is not supported here ({e}); a power loss may lose the last changes",
                dir.display()
            ));
        } else {
            return Err(fail(ProbeCheck::DirSync, e));
        }
    }
    for p in [&a, &b] {
        match fs::remove_file(p) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                let _ = fs::remove_file(&a);
                let _ = fs::remove_file(&b);
                return Err(StoreError::Other(format!(
                    "the file system at {} failed to remove its probe file: {e}",
                    dir.display()
                )));
            }
        }
    }
    Ok(warnings)
}

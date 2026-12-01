//! One-line state files: the lock mode (`.fotela-lock/mode`) and the index
//! epoch, recorded both in the data directory (`.fotela-lock/index_epoch`)
//! and next to the index (`db/index_epoch` in the cache folder).
//! State, not truth: the text is not validated here.

use crate::Result;
use crate::fsutil::{atomic_write, io_err, read_optional};
use std::path::{Path, PathBuf};

pub const LOCK_DIR: &str = ".fotela-lock";
const MODE: &str = "mode";
const INDEX_EPOCH: &str = "index_epoch";

/// `<root>/.fotela-lock/mode`, for messages.
pub fn mode_path(root: &Path) -> PathBuf {
    root.join(LOCK_DIR).join(MODE)
}

/// The recorded mode, trimmed of surrounding white space; `None` when the file does not exist.
pub fn read_mode(root: &Path) -> Result<Option<String>> {
    read_line(&mode_path(root))
}

/// Record `mode` (written as `"<mode>\n"`), creating `.fotela-lock/` if needed.
pub fn record_mode(root: &Path, mode: &str, flush: bool) -> Result<()> {
    atomic_write(&mode_path(root), format!("{mode}\n").as_bytes(), flush)
}

/// `<root>/.fotela-lock/index_epoch`: the session that last opened the data directory for writing.
pub fn data_epoch_path(root: &Path) -> PathBuf {
    root.join(LOCK_DIR).join(INDEX_EPOCH)
}

/// `<cache_dir>/db/index_epoch`: the session that last brought this index up to date.
pub fn cache_epoch_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("db").join(INDEX_EPOCH)
}

/// The epoch in `path`, trimmed; `None` when the file does not exist.
pub fn read_epoch(path: &Path) -> Result<Option<String>> {
    read_line(path)
}

/// Record `epoch` in `path` (written as `"<epoch>\n"`), creating its folder if needed.
pub fn record_epoch(path: &Path, epoch: &str, flush: bool) -> Result<()> {
    atomic_write(path, format!("{epoch}\n").as_bytes(), flush)
}

/// `<cache_dir>/db/lease_epoch`: the lease epoch of the writer whose session
/// last finished recovery with this index (lease mode only).
pub fn lease_epoch_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("db").join("lease_epoch")
}

const LEASE: &str = "lease.";

/// `<root>/.fotela-lock/lease.<epoch>`, for messages.
pub fn lease_path(root: &Path, epoch: u64) -> PathBuf {
    root.join(LOCK_DIR).join(format!("{LEASE}{epoch}"))
}

/// The epochs of every lease record (`lease.<number>`), ascending. Other
/// names, temporary files among them, are ignored; a record that exists but
/// cannot be read still counts by its number. No lock directory is no records.
pub fn lease_epochs(root: &Path) -> Result<Vec<u64>> {
    let dir = root.join(LOCK_DIR);
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err(&dir)(e)),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io_err(&dir))?;
        let name = entry.file_name();
        let Some(digits) = name.to_str().and_then(|n| n.strip_prefix(LEASE)) else {
            continue;
        };
        if !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
            && !digits.starts_with('0')
            && let Ok(n) = digits.parse()
        {
            out.push(n);
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// The bytes of a lease record, read by path afresh (so that NFS revalidates
/// it); `None` when it does not exist.
pub fn read_lease(root: &Path, epoch: u64) -> Result<Option<Vec<u8>>> {
    read_optional(&lease_path(root, epoch))
}

/// Create `lease.<epoch>` empty with `create_new`, creating the lock
/// directory if needed: true when this call created it, false when it
/// existed already (another process got there first).
pub fn create_lease(root: &Path, epoch: u64, flush: bool) -> Result<bool> {
    let dir = root.join(LOCK_DIR);
    std::fs::create_dir_all(&dir).map_err(io_err(&dir))?;
    let path = lease_path(root, epoch);
    match std::fs::File::create_new(&path) {
        Ok(_) => {
            if flush {
                crate::fsutil::sync_dir(&dir)?;
            }
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(io_err(&path)(e)),
    }
}

/// Replace `lease.<epoch>` with `bytes`: a temporary file, flushed, renamed
/// over it, so that a reader sees the old record or the new one, never a mix.
pub fn write_lease(root: &Path, epoch: u64, bytes: &[u8], flush: bool) -> Result<()> {
    atomic_write(&lease_path(root, epoch), bytes, flush)
}

/// Remove `lease.<epoch>`; gone already is fine.
pub fn remove_lease(root: &Path, epoch: u64) -> Result<()> {
    crate::fsutil::remove_optional(&lease_path(root, epoch)).map(drop)
}

/// Remove temporary files that other processes left in the lock directory
/// (a crash between writing one and renaming it). This process's own are
/// left alone. Best effort: a file that cannot be removed stays.
pub fn remove_stray_temporaries(root: &Path) {
    let dir = root.join(LOCK_DIR);
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    let own = format!("{}{}-", crate::fsutil::TMP_PREFIX, std::process::id());
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with(crate::fsutil::TMP_PREFIX) && !name.starts_with(&own) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether a failed `flock` means the file system has no locks at all
/// (`ENOLCK`, `EOPNOTSUPP`/`ENOTSUP`), as opposed to a real error.
pub fn lock_unsupported(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::Unsupported || no_locks_errno(e)
}

#[cfg(unix)]
fn no_locks_errno(e: &std::io::Error) -> bool {
    use rustix::io::Errno;
    let code = e.raw_os_error();
    [Errno::NOLCK, Errno::OPNOTSUPP, Errno::NOTSUP]
        .iter()
        .any(|errno| code == Some(errno.raw_os_error()))
}

#[cfg(not(unix))]
fn no_locks_errno(_e: &std::io::Error) -> bool {
    false
}

/// This computer's name, for messages that say who holds a lease.
pub fn host_name() -> String {
    #[cfg(unix)]
    {
        let name = rustix::system::uname().nodename().to_string_lossy().into_owned();
        if !name.is_empty() {
            return name;
        }
    }
    #[cfg(windows)]
    {
        if let Ok(name) = std::env::var("COMPUTERNAME")
            && !name.is_empty()
        {
            return name;
        }
    }
    "unknown".to_owned()
}

fn read_line(path: &Path) -> Result<Option<String>> {
    let Some(bytes) = read_optional(path)? else {
        return Ok(None);
    };
    let text = String::from_utf8(bytes).map_err(|e| io_err(path)(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;
    Ok(Some(text.trim().to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_that_was_never_recorded_reads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_mode(dir.path()).unwrap(), None);
    }

    #[test]
    fn a_recorded_mode_reads_back_trimmed() {
        let dir = tempfile::tempdir().unwrap();
        record_mode(dir.path(), "lockless", false).unwrap();
        assert_eq!(std::fs::read(mode_path(dir.path())).unwrap(), b"lockless\n");
        assert_eq!(read_mode(dir.path()).unwrap().as_deref(), Some("lockless"));
        std::fs::write(mode_path(dir.path()), "  flock \n\n").unwrap();
        assert_eq!(read_mode(dir.path()).unwrap().as_deref(), Some("flock"));
    }

    #[test]
    fn an_epoch_reads_back_as_written_and_as_none_before_that() {
        let dir = tempfile::tempdir().unwrap();
        let data = data_epoch_path(dir.path());
        let cache = cache_epoch_path(&dir.path().join("cache"));
        assert_eq!(cache, dir.path().join("cache").join("db").join("index_epoch"));
        assert_eq!(read_epoch(&data).unwrap(), None);
        assert_eq!(read_epoch(&cache).unwrap(), None);
        record_epoch(&data, "01J0", true).unwrap();
        record_epoch(&cache, "01J0", false).unwrap();
        assert_eq!(std::fs::read(&data).unwrap(), b"01J0\n");
        assert_eq!(read_epoch(&data).unwrap().as_deref(), Some("01J0"));
        assert_eq!(read_epoch(&cache).unwrap().as_deref(), Some("01J0"));
        record_epoch(&data, "01J1", true).unwrap();
        assert_eq!(read_epoch(&data).unwrap().as_deref(), Some("01J1"));
    }

    #[test]
    fn a_file_system_without_locks_is_told_from_a_real_error() {
        assert!(lock_unsupported(&std::io::Error::from(std::io::ErrorKind::Unsupported)));
        #[cfg(unix)]
        for errno in [
            rustix::io::Errno::NOLCK,
            rustix::io::Errno::OPNOTSUPP,
            rustix::io::Errno::NOTSUP,
        ] {
            assert!(
                lock_unsupported(&std::io::Error::from_raw_os_error(errno.raw_os_error())),
                "{errno:?}"
            );
        }
        assert!(!lock_unsupported(&std::io::Error::from(std::io::ErrorKind::PermissionDenied)));
        assert!(!lock_unsupported(&std::io::Error::from(std::io::ErrorKind::WouldBlock)));
    }

    #[test]
    fn lease_records_are_listed_by_number_and_nothing_else_counts() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(lease_epochs(dir.path()).unwrap(), Vec::<u64>::new());
        assert!(create_lease(dir.path(), 2, false).unwrap());
        assert!(
            !create_lease(dir.path(), 2, false).unwrap(),
            "the second create_new of one name loses"
        );
        assert_eq!(read_lease(dir.path(), 2).unwrap().as_deref(), Some(&b""[..]));
        write_lease(dir.path(), 2, b"{}", false).unwrap();
        write_lease(dir.path(), 10, b"{}", false).unwrap();
        let lock = dir.path().join(LOCK_DIR);
        for stray in ["lease.", "lease.x", "lease.01", "lease.3.tmp", ".tmp-1-2-3", "mode"] {
            std::fs::write(lock.join(stray), b"").unwrap();
        }
        assert_eq!(lease_epochs(dir.path()).unwrap(), vec![2, 10]);
        assert_eq!(read_lease(dir.path(), 2).unwrap().as_deref(), Some(&b"{}"[..]));
        assert_eq!(read_lease(dir.path(), 3).unwrap(), None);
        remove_stray_temporaries(dir.path());
        assert!(!lock.join(".tmp-1-2-3").exists(), "another process's temporary file goes");
        assert!(lock.join("mode").exists());
        remove_lease(dir.path(), 2).unwrap();
        remove_lease(dir.path(), 2).unwrap();
        assert_eq!(lease_epochs(dir.path()).unwrap(), vec![10]);
        assert!(!host_name().is_empty());
    }

    #[test]
    fn recording_a_mode_creates_the_lock_directory_and_nothing_else_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        record_mode(dir.path(), "lockless", true).unwrap();
        let top: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(top, vec![std::ffi::OsString::from(LOCK_DIR)]);
        let inside: Vec<_> = std::fs::read_dir(dir.path().join(LOCK_DIR))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(inside, vec![std::ffi::OsString::from("mode")]);
    }
}

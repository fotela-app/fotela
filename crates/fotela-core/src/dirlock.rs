//! How a data directory is kept to one writer: the lock mode, the file that
//! records it (`.fotela-lock/mode`), and the lock itself.

use crate::lease::{self, Kind, Lease, Owner, PreviousIndex, RealIo, RealPace, Timing};
use crate::{Env, Error, LockChoice, Result, io_err};
use fotela_store::lock_state::{self, mode_path, read_mode, record_mode};
use fotela_store::{Fence, FsFamily, FsKind};
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

const LOCK: &str = "LOCK";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockMode {
    Flock,
    Lease,
    None,
}

impl LockMode {
    pub(crate) fn text(self) -> &'static str {
        match self {
            LockMode::Flock => "flock",
            LockMode::Lease => "lease",
            LockMode::None => "none",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "flock" => Some(LockMode::Flock),
            "lease" => Some(LockMode::Lease),
            "none" => Some(LockMode::None),
            _ => None,
        }
    }
}

pub(crate) struct DirLock {
    mode: LockMode,
    /// The store writes the truth only while this is open; only a lease ever closes it.
    fence: Fence,
    /// Lease mode only. Declared before the `flock`, so that dropping the lock
    /// releases the lease while the `flock` still keeps this host's others out.
    lease: Option<Lease>,
    /// What the previous lease record said about the index (lease mode only).
    previous: Option<PreviousIndex>,
    _file: Option<File>,
}

impl DirLock {
    /// Resolve the mode, compare it with the recorded one, take the lock, and record the mode when this is the first exclusive open.
    pub(crate) fn acquire(root: &Path, kind: &FsKind, env: &Env, exclusive: bool) -> Result<DirLock> {
        let explicit = env.storage.lock != LockChoice::Auto;
        let mode = match env.storage.lock {
            LockChoice::Auto => match kind.family {
                FsFamily::Local => LockMode::Flock,
                FsFamily::Nfs | FsFamily::Smb => LockMode::Lease,
                FsFamily::Fuse => {
                    return Err(Error::Environment(format!(
                        "{} is on a FUSE mount ({}); fotela cannot tell what it does with locks, renames and flushes. To use it anyway, at your own risk, set FOTELA_LOCK=flock",
                        root.display(),
                        kind.name
                    )));
                }
                FsFamily::OtherNetwork => {
                    return Err(Error::Environment(format!(
                        "{} is on {}, a network file system fotela does not know; set FOTELA_LOCK to choose how it is locked",
                        root.display(),
                        kind.name
                    )));
                }
            },
            LockChoice::Flock => {
                if !kind.is_local() {
                    env.warning(&format!(
                        "{} is on {}; a flock there may not keep a second fotela process out",
                        root.display(),
                        kind.name
                    ));
                }
                LockMode::Flock
            }
            LockChoice::Lease => LockMode::Lease,
            LockChoice::None => {
                env.warning(&format!(
                    "FOTELA_LOCK=none: nothing stops a second fotela process from writing to {} at the same time",
                    root.display()
                ));
                LockMode::None
            }
        };

        let recorded = read_mode(root)?;
        if let Some(text) = &recorded {
            let Some(recorded) = LockMode::parse(text) else {
                return Err(Error::Environment(format!(
                    "{} says {text:?}, which is not a lock mode; remove it while no fotela process uses this directory",
                    mode_path(root).display()
                )));
            };
            if recorded != mode {
                let (recorded, resolved) = (recorded.text(), mode.text());
                return Err(Error::Environment(if explicit {
                    format!(
                        "this data directory is locked with {recorded} (recorded in {}), not {resolved}; to change it, stop every fotela process using it, remove that file, and open again",
                        mode_path(root).display()
                    )
                } else {
                    format!(
                        "this data directory is recorded as {recorded} in {}, but here it resolves to {resolved}; set FOTELA_LOCK={recorded} to keep it, or remove that file while nothing runs to accept the change",
                        mode_path(root).display()
                    )
                }));
            }
        }

        let fence = Fence::new();
        let (file, lease, previous) = match mode {
            LockMode::Flock => (Some(lock(root, exclusive)?), None, None),
            LockMode::Lease => {
                // The flock is a second gate: it keeps a process of this host
                // out at once, and one that opened in flock mode before a switch.
                let file = if env.storage.no_flock {
                    None
                } else {
                    lock_if_supported(root, exclusive)?
                };
                let taken = take_lease(root, env, exclusive, fence.clone())?;
                (file, Some(taken.lease), Some(taken.previous))
            }
            LockMode::None => (None, None, None),
        };

        if exclusive && recorded.is_none() {
            record_mode(root, mode.text(), env.tuning.durable)?;
        }
        if let (Some(lease), Some(hook)) = (&lease, &env.on_lease) {
            hook(lease.handle());
        }
        Ok(DirLock {
            mode,
            fence,
            lease,
            previous,
            _file: file,
        })
    }

    pub(crate) fn mode(&self) -> LockMode {
        self.mode
    }

    pub(crate) fn fence(&self) -> Fence {
        self.fence.clone()
    }

    pub(crate) fn lease(&self) -> Option<&Lease> {
        self.lease.as_ref()
    }

    /// In lease mode, what the previous holder said about the index.
    pub(crate) fn previous(&self) -> Option<PreviousIndex> {
        self.previous
    }
}

/// Take the lease: watch the newest record, saying who is waited for about
/// every ten seconds, then create the next one.
fn take_lease(root: &Path, env: &Env, exclusive: bool, fence: Fence) -> Result<lease::Taken> {
    let owner = Owner {
        host: lock_state::host_name(),
        pid: std::process::id(),
        started: env.clock.now().to_string(),
        command: env.storage.command.clone().unwrap_or_default(),
    };
    let io = Arc::new(RealIo {
        root: root.to_owned(),
        flush: env.tuning.durable,
    });
    let timing = Timing::from_ms(env.tuning.lease_ttl_ms);
    let mut said: Option<u64> = None;
    let mut waiting = |who: &str, left: std::time::Duration| {
        let bucket = left.as_secs().div_ceil(10);
        if said != Some(bucket) {
            said = Some(bucket);
            env.say(&format!(
                "waiting up to {} s to see whether {who} is still running",
                left.as_secs_f64().ceil() as u64
            ));
        }
    };
    let kind = if exclusive { Kind::Writer } else { Kind::Reader };
    lease::acquire(root, io, &RealPace::new(), timing, kind, owner, fence, &mut waiting)
}

/// The holder named by the newest lease record, if it can be read.
fn named_holder(root: &Path) -> Option<String> {
    let newest = *lock_state::lease_epochs(root).ok()?.last()?;
    let bytes = lock_state::read_lease(root, newest).ok()??;
    lease::decode(&bytes).map(|b| lease::describe(&b))
}

/// In lease mode: an `flock` where the file system has one. "No locks here"
/// is not an error; a lock held by another process is, named from its lease
/// record when that can be read.
fn lock_if_supported(root: &Path, exclusive: bool) -> Result<Option<File>> {
    match lock(root, exclusive) {
        Ok(file) => Ok(Some(file)),
        Err(Error::Io { source, .. }) if lock_state::lock_unsupported(&source) => Ok(None),
        Err(Error::Environment(_)) if named_holder(root).is_some() => Err(Error::Environment(format!(
            "{} is in use by {}",
            root.display(),
            named_holder(root).expect("just read")
        ))),
        Err(e) => Err(e),
    }
}

fn lock(root: &Path, exclusive: bool) -> Result<File> {
    let path = root.join(LOCK);
    // Opened for reading as well: Windows refuses to lock a file that was
    // opened only for appending ("Access is denied").
    let file = File::options()
        .create(true)
        .read(true)
        .append(true)
        .open(&path)
        .map_err(io_err(&path))?;
    // A lock that was just released can still look held for a moment. The
    // likely cause: while another thread of this process starts a child
    // program (a decoder), the new process briefly holds a copy of every
    // descriptor, this one included, until its exec closes them. (Tests that
    // start no child program almost never see it.) So "in use" is said only
    // after the lock has stayed taken for a quarter of a second.
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
    let locked = loop {
        let attempt = if exclusive { file.try_lock() } else { file.try_lock_shared() };
        match attempt {
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            other => break other,
        }
    };
    match locked {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(Error::Environment(format!(
            "{} is in use by another fotela process (a running `fotela serve` holds it for as long as it runs)",
            root.display()
        ))),
        Err(std::fs::TryLockError::Error(e)) => Err(io_err(&path)(e)),
    }
}

//! The fence: one flag, shared between the lock and the store, that makes
//! every write to the truth refuse once this process must not write any more
//! (design §29, OpenSpec `lockless-filesystems` D5).
//!
//! In lease mode the lease sets it when the lease is lost (another process
//! took over, or the heartbeat has not succeeded for half the lifetime), and
//! a signal sets it to "stopping" so that the release comes after the last
//! write. In every other mode nothing ever sets it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const OPEN: u8 = 0;
const STOPPING: u8 = 1;
const LOST: u8 = 2;

/// Why the store refuses to write, once it does.
pub const LEASE_LOST: &str = "this process has lost its lease on the data directory (another fotela process took it over, or the directory could not be reached for half the lease lifetime), so it writes nothing more; a write already under way may have broken the journal, and `fotela verify` shows where";
pub const STOPPING_TEXT: &str = "fotela is stopping (asked to by a signal), so it writes nothing more";

/// Cheap to clone; every clone is the same flag.
#[derive(Clone, Debug, Default)]
pub struct Fence(Arc<AtomicU8>);

impl Fence {
    /// A fence that is open, and stays so unless someone closes it.
    pub fn new() -> Self {
        Self::default()
    }

    /// `Err` once the fence is closed: the one check at the start of every
    /// method that writes the truth.
    pub fn check(&self) -> crate::Result<()> {
        match self.0.load(Ordering::SeqCst) {
            OPEN => Ok(()),
            STOPPING => Err(crate::StoreError::Fenced(STOPPING_TEXT)),
            _ => Err(crate::StoreError::Fenced(LEASE_LOST)),
        }
    }

    /// Refuse every later write because the process is stopping. Does
    /// nothing once the lease is lost.
    pub fn stop(&self) {
        let _ = self.0.compare_exchange(OPEN, STOPPING, Ordering::SeqCst, Ordering::SeqCst);
    }

    /// Refuse every later write because the lease is lost. Final.
    pub fn lose(&self) {
        self.0.store(LOST, Ordering::SeqCst);
    }

    pub fn is_open(&self) -> bool {
        self.0.load(Ordering::SeqCst) == OPEN
    }

    pub fn is_lost(&self) -> bool {
        self.0.load(Ordering::SeqCst) == LOST
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fence_refuses_once_closed_and_a_lost_lease_is_not_undone_by_stopping() {
        let f = Fence::new();
        assert!(f.check().is_ok() && f.is_open());
        let g = f.clone();
        g.stop();
        assert!(matches!(f.check(), Err(crate::StoreError::Fenced(t)) if t == STOPPING_TEXT));
        g.lose();
        assert!(matches!(f.check(), Err(crate::StoreError::Fenced(t)) if t == LEASE_LOST));
        f.stop();
        assert!(f.is_lost());
    }
}

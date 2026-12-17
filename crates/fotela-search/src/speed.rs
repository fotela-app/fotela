//! How hard the helper works while it embeds photos, so that the rest of the
//! computer stays responsive: the lowest CPU priority (chosen at start, as it
//! cannot be raised again), the threads of the matrix products, and how much
//! of the time it is busy (after a photo it waits in proportion).

use std::time::Duration;

/// The lowest CPU priority for this process: nice 19 on Unix. On Windows
/// `fotela` starts the helper in the idle priority class instead.
pub fn lower_priority() -> Result<(), String> {
    #[cfg(unix)]
    {
        rustix::process::setpriority_process(None, 19).map_err(|e| format!("cannot lower the priority: {e}"))
    }
    #[cfg(not(unix))]
    {
        Ok(())
    }
}

/// What `fotela` asks for, kept by the helper.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Speed {
    /// Threads for the matrix products, at least 1.
    pub threads: usize,
    /// The share of the time spent embedding photos, above 0 and at most 1.
    pub busy: f64,
}

impl Default for Speed {
    fn default() -> Speed {
        Speed { threads: 1, busy: 1.0 }
    }
}

impl Speed {
    pub fn new(threads: usize, busy: f64) -> Result<Speed, String> {
        if threads == 0 || threads > 256 || !(busy > 0.0 && busy <= 1.0) {
            return Err(format!("{threads} threads busy {busy} of the time is not a speed"));
        }
        Ok(Speed { threads, busy })
    }

    /// Makes the matrix products use this many threads from now on.
    pub fn apply(&self) {
        use tract_linalg::multithread::{Executor, set_default_executor};
        set_default_executor(if self.threads > 1 {
            Executor::multithread(self.threads)
        } else {
            Executor::SingleThread
        });
    }

    /// How long to wait after a photo that took `took`, to be busy only
    /// `busy` of the time.
    pub fn rest_after(&self, took: Duration) -> Duration {
        took.mul_f64((1.0 - self.busy) / self.busy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_half_the_time_waits_as_long_as_the_photo_took() {
        let half = Speed::new(2, 0.5).unwrap();
        assert_eq!(half.rest_after(Duration::from_millis(800)), Duration::from_millis(800));
        assert_eq!(Speed::default().rest_after(Duration::from_secs(1)), Duration::ZERO);
        assert!(Speed::new(0, 0.5).is_err());
        assert!(Speed::new(2, 0.0).is_err());
        assert!(Speed::new(2, 1.5).is_err());
    }
}

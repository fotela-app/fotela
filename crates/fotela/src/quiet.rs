//! The requests being answered, so that background work (faces, search)
//! gives way to them: a photo is looked at only while no request is being
//! answered and none has been for [`QUIET`], so that the requests of a page
//! that come one after another are answered first, but no longer than
//! [`PATIENCE`] for each photo, so that a request that lasts does not stop
//! the work.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub(crate) const QUIET: Duration = Duration::from_millis(20);
pub(crate) const PATIENCE: Duration = Duration::from_secs(2);

/// Every request `serve` answers, between the routes and the background workers.
pub(crate) struct Requests {
    start: Instant,
    /// The requests being answered.
    answering: AtomicUsize,
    /// Milliseconds after `start` when the last request was answered.
    answered: AtomicU64,
}

/// A request being answered, from [`Requests::asked`] until it is dropped.
pub(crate) struct Asked<'a>(&'a Requests);

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        let requests = self.0;
        requests
            .answered
            .store(requests.start.elapsed().as_millis() as u64, Ordering::Relaxed);
        requests.answering.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Requests {
    pub(crate) fn new() -> Requests {
        Requests {
            start: Instant::now(),
            answering: AtomicUsize::new(0),
            answered: AtomicU64::new(0),
        }
    }

    /// A request came in: background work waits until it is answered, and
    /// [`QUIET`] after.
    pub(crate) fn asked(&self) -> Asked<'_> {
        self.answering.fetch_add(1, Ordering::Relaxed);
        Asked(self)
    }

    /// Waits until no request is being answered and none has been for
    /// [`QUIET`], or [`PATIENCE`] at most.
    pub(crate) fn wait_quiet(&self) {
        let began = Instant::now();
        loop {
            let busy = self.answering.load(Ordering::Relaxed) > 0;
            let last = Duration::from_millis(self.answered.load(Ordering::Relaxed));
            let quiet = if busy {
                Duration::ZERO
            } else {
                self.start.elapsed().saturating_sub(last)
            };
            let waited = began.elapsed();
            if quiet >= QUIET || waited >= PATIENCE {
                return;
            }
            std::thread::sleep((QUIET - quiet).min(PATIENCE - waited));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How long [`Requests::wait_quiet`] waited.
    fn waited(requests: &Requests) -> Duration {
        let began = Instant::now();
        requests.wait_quiet();
        began.elapsed()
    }

    #[test]
    fn a_photo_is_looked_at_between_the_answers_of_a_client_that_keeps_asking() {
        let requests = Requests::new();
        std::thread::scope(|s| {
            // Asked every 50 ms for 2 s, each answered in a millisecond.
            s.spawn(|| {
                for _ in 0..40 {
                    let asked = requests.asked();
                    std::thread::sleep(Duration::from_millis(1));
                    drop(asked);
                    std::thread::sleep(Duration::from_millis(49));
                }
            });
            for _ in 0..10 {
                let took = waited(&requests);
                assert!(took < Duration::from_secs(1), "{took:?}");
            }
        });
    }

    #[test]
    fn a_photo_waits_for_a_request_being_answered_and_for_a_long_one_no_longer_than_patience() {
        let requests = Requests::new();
        for (held, least, most) in [
            (Duration::from_millis(300), Duration::from_millis(250), Duration::from_secs(1)),
            (
                PATIENCE + Duration::from_secs(1),
                PATIENCE,
                PATIENCE + Duration::from_millis(500),
            ),
        ] {
            let (taken, asked) = std::sync::mpsc::channel();
            std::thread::scope(|s| {
                s.spawn(|| {
                    let _asked = requests.asked();
                    taken.send(()).unwrap();
                    std::thread::sleep(held);
                });
                asked.recv().unwrap();
                let took = waited(&requests);
                assert!(took >= least && took < most, "held {held:?}: waited {took:?}");
            });
        }
    }
}

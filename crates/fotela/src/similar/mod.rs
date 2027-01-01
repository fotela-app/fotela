//! Similar photos in `serve`: a thread looks for them in the background, at a speed of its own
//! ([`worker`]), and a person who can write to the library decides what is kept.
//!
//! The desk is between the two. The worker publishes what it knows of each library whole, so that
//! no request waits for it; whoever changes something a group is made of says so
//! ([`SimilarDesk::changed`]), and a list that must show it waits for it ([`SimilarDesk::fresh`]).
#![allow(dead_code, reason = "similar-photos: until briefs 09 to 13 use it")]

pub(crate) mod keep;
pub(crate) mod kept;
pub(crate) mod list;
pub(crate) mod settings;
pub(crate) mod state;
mod worker;

pub(crate) use worker::start;

use crate::serve::Failure;
use axum::http::StatusCode;
use fotela_core::similar::{Group, SimilarPhoto};
use fotela_protocol::{LibraryId, Timestamp};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the work waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Waiting {
    /// So many photos are still to get their vector.
    SearchIndexing(u64),
    Faces,
    Backup,
    LookOnly,
    /// There is too little space to make the thumbnails that are missing.
    DiskFull,
}

/// Why only plain copies are looked for, among all photos or those without a vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Limited {
    SearchOff,
    SearchPaused,
    /// Nobody who makes vectors can be reached.
    SearchWaiting,
    SearchPassedOver,
    /// Which score two shots of one moment reach was never measured for the model in use.
    ModelUnmeasured,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Count {
    pub(crate) done: u64,
    pub(crate) total: u64,
}

/// A library as the routes see it, replaced whole.
#[derive(Clone, Default)]
pub(crate) struct Published {
    /// What the places in `groups` are places in.
    pub(crate) photos: Arc<Vec<SimilarPhoto>>,
    /// The newest import first.
    pub(crate) groups: Arc<Vec<Group>>,
    pub(crate) fingerprints: Count,
    pub(crate) compared: Count,
    pub(crate) passed_over: u64,
    /// Photos that were not compared, as they have no vector and none is on its way.
    pub(crate) without_vector: u64,
    pub(crate) waiting: Option<Waiting>,
    pub(crate) limited: Option<Limited>,
    /// Something is still to do.
    pub(crate) left: bool,
    /// The time one photo takes at the speed now, rest included; none while it is too early to tell.
    pub(crate) per_photo: Option<Duration>,
    /// Photos still to do of the libraries before it in line.
    pub(crate) ahead: u64,
    pub(crate) last_looked: Option<Timestamp>,
}

#[derive(Default)]
struct Wake {
    woken: bool,
    /// How often something changed that groups are made of.
    asked: u64,
    /// The groups published hold every change up to this one.
    made: u64,
}

/// Similar photos, between the worker and the routes.
#[derive(Default)]
pub(crate) struct SimilarDesk {
    published: RwLock<HashMap<LibraryId, Arc<Published>>>,
    wake: Mutex<Wake>,
    /// Both ways: the worker is woken, and the groups were made again.
    turned: Condvar,
}

impl SimilarDesk {
    /// A person did something, or a setting changed: look soon, and make the groups again.
    pub(crate) fn changed(&self) {
        let mut wake = lock(&self.wake);
        wake.woken = true;
        wake.asked += 1;
        drop(wake);
        self.turned.notify_all();
    }

    /// Whether [`SimilarDesk::changed`] came since it was last taken; `take` takes it.
    pub(crate) fn woken(&self, take: bool) -> bool {
        let mut wake = lock(&self.wake);
        if take { std::mem::take(&mut wake.woken) } else { wake.woken }
    }

    /// Waits for [`SimilarDesk::changed`] or `at_most`, and says whether it came.
    pub(crate) fn wait_wake(&self, at_most: Duration) -> bool {
        let (mut wake, _) = self
            .turned
            .wait_timeout_while(lock(&self.wake), at_most, |w| !w.woken)
            .unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut wake.woken)
    }

    /// What the worker last published of a library.
    pub(crate) fn published(&self, lib: &LibraryId) -> Option<Arc<Published>> {
        self.published
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(lib)
            .cloned()
    }

    pub(crate) fn publish(&self, lib: &LibraryId, published: Option<Published>) {
        let mut all = self.published.write().unwrap_or_else(PoisonError::into_inner);
        match published {
            Some(p) => all.insert(lib.clone(), Arc::new(p)),
            None => all.remove(lib),
        };
    }

    /// How often something changed until now: the worker reads it before it reads the index, and
    /// gives it to [`SimilarDesk::made`] once the groups of every library are published.
    pub(crate) fn asked(&self) -> u64 {
        lock(&self.wake).asked
    }

    pub(crate) fn made(&self, asked: u64) {
        let mut wake = lock(&self.wake);
        wake.made = wake.made.max(asked);
        drop(wake);
        self.turned.notify_all();
    }

    /// Waits until the groups hold every change made before this was called, or `at_most`. Blocks.
    pub(crate) fn fresh(&self, at_most: Duration) {
        let until = Instant::now() + at_most;
        let mut wake = lock(&self.wake);
        let asked = wake.asked;
        while wake.made < asked {
            let Some(left) = until.checked_duration_since(Instant::now()).filter(|l| !l.is_zero()) else {
                return;
            };
            (wake, _) = self.turned.wait_timeout(wake, left).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// What a route answers until its handler is written.
fn not_yet() -> Failure {
    Failure(StatusCode::NOT_IMPLEMENTED, "not written yet".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_waits_for_the_groups_made_after_the_last_change() {
        let desk = SimilarDesk::default();
        desk.fresh(Duration::from_secs(5));
        desk.changed();
        std::thread::scope(|s| {
            s.spawn(|| {
                assert!(desk.wait_wake(Duration::from_secs(5)));
                let asked = desk.asked();
                std::thread::sleep(Duration::from_millis(50));
                desk.made(asked);
            });
            let began = Instant::now();
            desk.fresh(Duration::from_secs(5));
            assert!(began.elapsed() < Duration::from_secs(5));
        });
        assert_eq!(lock(&desk.wake).made, 1);
    }

    #[test]
    fn a_list_does_not_wait_for_a_worker_that_is_busy() {
        let desk = SimilarDesk::default();
        desk.changed();
        desk.fresh(Duration::from_millis(20));
        assert_eq!(lock(&desk.wake).made, 0);
    }
}

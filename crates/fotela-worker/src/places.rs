//! Who may use the worker now. It has a fixed number of places; a household with none is told to ask
//! again, and is remembered as waiting for a while. While somebody waits, whoever had a place for
//! its turn (`fotela_job::TURN`) gives it up between two photos, and does not get it back before those who wait.

use crate::households::Id;
use std::time::{Duration, Instant};

/// How long somebody told to ask again is waited for: twice the longest they are told, and more.
const WAITS: Duration = Duration::from_secs(25);
/// The longest anybody is told to wait before asking again.
const AGAIN: u64 = 10;

pub struct Places {
    total: usize,
    /// The most places one household has at once.
    each: usize,
    /// How long a place is kept that somebody waits for.
    turn: Duration,
    held: Vec<Held>,
    /// In the order they first asked.
    waiting: Vec<Waiting>,
    last: u64,
}

struct Held {
    place: u64,
    household: Id,
    since: Instant,
    /// Since when it has had no photo to work on.
    idle: Option<Instant>,
    /// It was told to go, and is being cleared.
    leaving: bool,
}

struct Waiting {
    household: Id,
    until: Instant,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Asked {
    Granted(u64),
    /// Every place is taken: ask again in so many seconds.
    Busy(u32),
}

impl Places {
    pub fn new(total: usize, each: usize, turn: Duration) -> Places {
        Places {
            total: total.max(1),
            each: each.max(1),
            turn,
            held: Vec::new(),
            waiting: Vec::new(),
            last: 0,
        }
    }

    pub fn ask(&mut self, household: Id, now: Instant) -> Asked {
        self.waiting.retain(|w| w.until > now);
        let has = self.held.iter().filter(|h| h.household == household).count();
        let at = self.waiting.iter().position(|w| w.household == household);
        // One place is kept for each who waited longer.
        let before = at.unwrap_or(self.waiting.len());
        if has < self.each && self.held.len() + before < self.total {
            if let Some(at) = at {
                self.waiting.remove(at);
            }
            self.last += 1;
            self.held.push(Held {
                place: self.last,
                household,
                since: now,
                idle: Some(now),
                leaving: false,
            });
            return Asked::Granted(self.last);
        }
        // Its connection may have been lost with nothing said, as when its computer lost power: it
        // gets no answer until the worker finds out, unless that place is given up now.
        let long = self.turn / 4;
        let unused =
            |h: &&mut Held| h.household == household && h.idle.is_some_and(|since| now.saturating_duration_since(since) >= long);
        if let Some(held) = self.held.iter_mut().find(unused) {
            held.leaving = true;
            return Asked::Busy(1);
        }
        // Who has a place already is not waited for: another one is only more of the same.
        if has == 0 {
            let until = now + WAITS;
            match at {
                Some(at) => self.waiting[at].until = until,
                None => self.waiting.push(Waiting { household, until }),
            }
        }
        let left = |h: &Held| self.turn.saturating_sub(now.saturating_duration_since(h.since)).as_secs();
        let soonest = self.held.iter().map(left).min().unwrap_or(0);
        Asked::Busy(soonest.clamp(1, AGAIN) as u32)
    }

    /// The one in `place` has nothing to do since `since`, or has a photo again.
    pub fn idle(&mut self, place: u64, since: Option<Instant>) {
        if let Some(held) = self.held.iter_mut().find(|h| h.place == place) {
            held.idle = since;
        }
    }

    /// Whether the one in `place` has to go now, asked between two photos. Said once, it holds.
    pub fn must_leave(&mut self, place: u64, now: Instant) -> bool {
        self.waiting.retain(|w| w.until > now);
        let free = self.total - self.held.iter().filter(|h| !h.leaving).count();
        let Some(at) = self.held.iter().position(|h| h.place == place) else {
            return true;
        };
        let held = &self.held[at];
        let over = now.saturating_duration_since(held.since) >= self.turn;
        if !held.leaving && over && self.waiting.iter().filter(|w| w.household != held.household).count() > free {
            self.held[at].leaving = true;
        }
        self.held[at].leaving
    }

    /// The place is cleared, and can be another's.
    pub fn give_up(&mut self, place: u64) {
        self.held.retain(|h| h.place != place);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fotela_job::TURN;

    const A: Id = [1; 32];
    const B: Id = [2; 32];
    const C: Id = [3; 32];

    fn granted(asked: Asked) -> u64 {
        match asked {
            Asked::Granted(place) => place,
            busy => panic!("{busy:?}"),
        }
    }

    #[test]
    fn a_place_is_kept_while_nobody_waits_and_given_up_after_a_minute_when_somebody_does() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut places = Places::new(1, 1, TURN);
        let a = granted(places.ask(A, at(0)));
        assert!(!places.must_leave(a, at(3600)), "nobody waits");
        assert_eq!(places.ask(B, at(3600)), Asked::Busy(1));
        assert!(places.must_leave(a, at(3601)));
        // It is still being cleared: nobody has the place yet.
        assert_eq!(places.ask(B, at(3601)), Asked::Busy(1));
        places.give_up(a);
        // The one that left does not take it from under the one that waits.
        assert_eq!(places.ask(A, at(3602)), Asked::Busy(1));
        let b = granted(places.ask(B, at(3603)));
        // A minute for B, whoever waits, and A is told when to come.
        assert!(!places.must_leave(b, at(3650)));
        assert_eq!(places.ask(A, at(3604)), Asked::Busy(10));
        assert_eq!(places.ask(A, at(3659)), Asked::Busy(4));
        assert!(places.must_leave(b, at(3663)));
    }

    #[test]
    fn those_who_wait_are_served_in_the_order_they_came_and_forgotten_when_they_do_not_come_back() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut places = Places::new(1, 1, TURN);
        let a = granted(places.ask(A, at(0)));
        places.ask(B, at(1));
        places.ask(C, at(2));
        places.give_up(a);
        assert!(matches!(places.ask(C, at(3)), Asked::Busy(_)), "B came first");
        // B does not come back.
        granted(places.ask(C, at(27)));
        let mut places = Places::new(1, 1, TURN);
        let a = granted(places.ask(A, at(0)));
        places.ask(B, at(50));
        assert!(!places.must_leave(a, at(80)), "nobody waits any more");
    }

    #[test]
    fn a_household_has_no_more_than_its_places_and_only_one_leaves_for_one_who_waits() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut places = Places::new(3, 2, TURN);
        let first = granted(places.ask(A, at(0)));
        let second = granted(places.ask(A, at(0)));
        assert!(matches!(places.ask(A, at(0)), Asked::Busy(_)), "a third");
        assert!(!places.must_leave(first, at(100)), "it does not wait for itself");
        granted(places.ask(B, at(100)));
        places.ask(C, at(100));
        assert!(places.must_leave(first, at(101)));
        assert!(!places.must_leave(second, at(101)), "one is enough for one");
        assert!(places.must_leave(first, at(101)), "what was said holds");
        places.give_up(first);
        granted(places.ask(C, at(102)));
    }

    #[test]
    fn a_household_gets_the_place_its_own_lost_connection_holds() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut places = Places::new(1, 1, TURN);
        let lost = granted(places.ask(A, at(0)));
        places.idle(lost, None);
        assert_eq!(places.ask(A, at(20)), Asked::Busy(10), "it has a photo");
        places.idle(lost, Some(at(20)));
        places.ask(A, at(30));
        assert!(!places.must_leave(lost, at(30)), "it may have another one soon");
        assert_eq!(places.ask(B, at(36)), Asked::Busy(10), "of no concern to another");
        assert!(!places.must_leave(lost, at(36)));
        assert_eq!(places.ask(A, at(36)), Asked::Busy(1));
        assert!(places.must_leave(lost, at(36)));
        places.give_up(lost);
        granted(places.ask(B, at(37)));
    }
}

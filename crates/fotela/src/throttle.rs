//! Slowing down password guessing.
//!
//! A table of failed logins per pair of address and login name, kept in
//! memory only. The time comes in as an argument, never from a clock.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;

/// The most pairs the table holds.
const MAX_PAIRS: usize = 10_000;

/// The longest part of a login name that is part of the key, in bytes.
const MAX_LOGIN_BYTES: usize = 64;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// From this many consecutive failures on, the next attempt must wait.
    pub delay_after: u32,
    /// The longest such wait.
    pub delay_max_ms: u64,
    /// At this many consecutive failures the pair is refused for `lock_ms`.
    pub lock_after: u32,
    pub lock_ms: u64,
}

impl From<&fotela_core::Tuning> for Limits {
    fn from(t: &fotela_core::Tuning) -> Self {
        Self {
            delay_after: t.login_delay_after,
            delay_max_ms: t.login_delay_max_ms,
            lock_after: t.login_lock_after,
            lock_ms: t.login_lock_ms,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Go,
    Wait { ms: u64 },
}

/// The failures of one pair.
#[derive(Debug, Clone, Copy)]
struct Failures {
    /// Consecutive failures.
    n: u32,
    /// When the latest one happened.
    last: u64,
}

pub struct Throttle {
    table: Mutex<HashMap<(IpAddr, String), Failures>>,
    limits: Limits,
}

impl Throttle {
    pub fn new(limits: Limits) -> Self {
        Self {
            table: Mutex::new(HashMap::new()),
            limits,
        }
    }

    /// May a login for `login` from `addr` be checked now? Changes nothing.
    pub fn check(&self, addr: IpAddr, login: &str, now_ms: u64) -> Verdict {
        let table = self.lock();
        let Some(f) = table.get(&(addr, key_login(login))) else {
            return Verdict::Go;
        };
        if self.forgotten(f, now_ms) {
            return Verdict::Go;
        }
        match self.until(f) {
            Some(until) if until > now_ms => Verdict::Wait { ms: until - now_ms },
            _ => Verdict::Go,
        }
    }

    /// The attempt was checked and the password was wrong (or the login unknown, or the account disabled).
    pub fn failed(&self, addr: IpAddr, login: &str, now_ms: u64) {
        let mut table = self.lock();
        let key = (addr, key_login(login));
        if !table.contains_key(&key) && table.len() >= MAX_PAIRS {
            table.retain(|_, f| !self.forgotten(f, now_ms));
            if table.len() >= MAX_PAIRS {
                // The pair with the fewest failures goes, the oldest of those: a flood of
                // new names from someone who has locked a name must not push that name
                // out and give its guesser a fresh count.
                let least = table.iter().min_by_key(|(_, f)| (f.n, f.last)).map(|(k, _)| k.clone());
                if let Some(least) = least {
                    table.remove(&least);
                }
            }
        }
        let f = table.entry(key).or_insert(Failures { n: 0, last: now_ms });
        if self.forgotten(f, now_ms) {
            f.n = 0;
        }
        // A failure while refused still counts, so a race cannot bypass the count.
        f.n = f.n.saturating_add(1);
        f.last = now_ms;
    }

    /// The attempt succeeded: forget the pair's failures.
    pub fn succeeded(&self, addr: IpAddr, login: &str) {
        self.lock().remove(&(addr, key_login(login)));
    }

    /// Pairs held, for tests.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(IpAddr, String), Failures>> {
        // The table stays usable even if a holder panicked: every change to it is one step.
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// True when the pair's latest failure is more than `lock_ms` ago.
    fn forgotten(&self, f: &Failures, now_ms: u64) -> bool {
        now_ms.saturating_sub(f.last) > self.limits.lock_ms
    }

    /// Until when the pair must wait, or `None` when it need not.
    fn until(&self, f: &Failures) -> Option<u64> {
        let l = &self.limits;
        if f.n >= l.lock_after {
            return Some(f.last.saturating_add(l.lock_ms));
        }
        if f.n < l.delay_after {
            return None;
        }
        let doublings = f.n - l.delay_after;
        let delay = 1u64
            .checked_shl(doublings)
            .map_or(u64::MAX, |p| p.saturating_mul(1000))
            .min(l.delay_max_ms);
        Some(f.last.saturating_add(delay))
    }
}

/// The login part of a key: lower-cased, cut to its first 64 bytes at a character boundary.
fn key_login(login: &str) -> String {
    let mut end = login.len().min(MAX_LOGIN_BYTES);
    while !login.is_char_boundary(end) {
        end -= 1;
    }
    // ASCII lower-casing keeps every byte length, so cutting first is the same.
    login[..end].to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    const A: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));
    const B: IpAddr = IpAddr::V6(Ipv6Addr::LOCALHOST);
    const T: u64 = 1_000_000;

    fn limits() -> Limits {
        Limits {
            delay_after: 5,
            delay_max_ms: 30_000,
            lock_after: 20,
            lock_ms: 900_000,
        }
    }

    /// `count` failures for `login` from `addr`, all at `now_ms`.
    fn fail(t: &Throttle, addr: IpAddr, login: &str, count: u32, now_ms: u64) {
        for _ in 0..count {
            t.failed(addr, login, now_ms);
        }
    }

    #[test]
    fn the_first_failures_cost_nothing() {
        let t = Throttle::new(limits());
        fail(&t, A, "anna", 4, T);
        assert_eq!(t.check(A, "anna", T), Verdict::Go);
    }

    #[test]
    fn from_the_fifth_failure_each_attempt_waits_twice_as_long_up_to_the_cap() {
        let table = [
            (5, 1000),
            (6, 2000),
            (7, 4000),
            (8, 8000),
            (9, 16_000),
            (10, 30_000),
            (19, 30_000),
        ];
        for (failures, ms) in table {
            let t = Throttle::new(limits());
            fail(&t, A, "anna", failures, T);
            assert_eq!(t.check(A, "anna", T), Verdict::Wait { ms }, "after {failures} failures");
        }
    }

    #[test]
    fn the_wait_runs_out() {
        let t = Throttle::new(limits());
        fail(&t, A, "anna", 5, T);
        assert_eq!(t.check(A, "anna", T + 999), Verdict::Wait { ms: 1 });
        assert_eq!(t.check(A, "anna", T + 1000), Verdict::Go);
    }

    #[test]
    fn twenty_failures_lock_the_pair_for_the_lock_period() {
        let t = Throttle::new(limits());
        fail(&t, A, "anna", 20, T);
        assert_eq!(t.check(A, "anna", T), Verdict::Wait { ms: 900_000 });
        assert_eq!(t.check(A, "anna", T + 899_999), Verdict::Wait { ms: 1 });
        assert_eq!(t.check(A, "anna", T + 900_000), Verdict::Go);
    }

    #[test]
    fn after_the_lock_period_the_count_starts_again() {
        let t = Throttle::new(limits());
        fail(&t, A, "anna", 20, T);
        let later = T + 900_001;
        assert_eq!(t.check(A, "anna", later), Verdict::Go);
        // The next failure is the first again: four more still cost nothing.
        fail(&t, A, "anna", 4, later);
        assert_eq!(t.check(A, "anna", later), Verdict::Go);
        fail(&t, A, "anna", 1, later);
        assert_eq!(t.check(A, "anna", later), Verdict::Wait { ms: 1000 });

        // Exactly `lock_ms` after the latest failure the pair is not yet forgotten:
        // a failure then is the 21st and locks again.
        let t = Throttle::new(limits());
        fail(&t, A, "anna", 20, T);
        fail(&t, A, "anna", 1, T + 900_000);
        assert_eq!(t.check(A, "anna", T + 900_000), Verdict::Wait { ms: 900_000 });
    }

    #[test]
    fn a_success_forgets_the_failures() {
        let t = Throttle::new(limits());
        fail(&t, A, "anna", 20, T);
        t.succeeded(A, "anna");
        assert_eq!(t.check(A, "anna", T), Verdict::Go);
        assert_eq!(t.len(), 0);
        fail(&t, A, "anna", 4, T);
        assert_eq!(t.check(A, "anna", T), Verdict::Go);
    }

    #[test]
    fn another_login_from_the_same_address_is_not_slowed() {
        let t = Throttle::new(limits());
        fail(&t, A, "anna", 20, T);
        assert_eq!(t.check(A, "bert", T), Verdict::Go);
    }

    #[test]
    fn the_same_login_from_another_address_is_not_slowed() {
        let t = Throttle::new(limits());
        fail(&t, A, "anna", 20, T);
        assert_eq!(t.check(B, "anna", T), Verdict::Go);
    }

    #[test]
    fn login_names_differing_only_in_case_are_one_pair() {
        let t = Throttle::new(limits());
        fail(&t, A, "Anna", 3, T);
        fail(&t, A, "ANNA", 2, T);
        assert_eq!(t.check(A, "anna", T), Verdict::Wait { ms: 1000 });
        assert_eq!(t.len(), 1);
    }

    #[test]
    fn a_very_long_login_name_is_one_bounded_key() {
        let t = Throttle::new(limits());
        let first = "a".repeat(10_000);
        let second = format!("{}{}", "a".repeat(64), "b".repeat(9_936));
        fail(&t, A, &first, 5, T);
        assert_eq!(t.check(A, &second, T), Verdict::Wait { ms: 1000 });
        assert_eq!(t.len(), 1);
        // A cut inside a character falls back to the boundary before it.
        let wide = format!("{}é{}", "a".repeat(63), "x".repeat(100));
        assert_eq!(key_login(&wide), "a".repeat(63));
    }

    #[test]
    fn the_table_never_holds_more_than_ten_thousand_pairs() {
        let t = Throttle::new(limits());
        for i in 0..MAX_PAIRS as u64 {
            t.failed(A, &format!("user{i}"), T + i);
        }
        assert_eq!(t.len(), MAX_PAIRS);
        // Full of live pairs with one failure each: the one with the oldest failure goes.
        fail(&t, A, "newcomer", 5, T + 20_000);
        assert_eq!(t.len(), MAX_PAIRS);
        assert!(!t.lock().contains_key(&(A, "user0".to_string())));
        assert!(t.lock().contains_key(&(A, "user9999".to_string())));
        fail(&t, A, "user1", 4, T + 20_000);
        assert_eq!(t.check(A, "user1", T + 20_000), Verdict::Wait { ms: 1000 });
        assert_eq!(t.check(A, "newcomer", T + 20_000), Verdict::Wait { ms: 1000 });
        // Much later every old pair is forgotten and dropped together.
        let later = T + 20_000 + 900_001;
        for i in 0..100 {
            t.failed(B, &format!("late{i}"), later);
        }
        assert_eq!(t.len(), 100);
    }

    #[test]
    fn a_flood_of_other_names_does_not_push_a_locked_name_out_of_the_table() {
        let t = Throttle::new(limits());
        fail(&t, A, "anna", 20, T);
        for i in 0..(MAX_PAIRS as u64 + 500) {
            t.failed(A, &format!("flood{i}"), T + 1 + i);
        }
        assert_eq!(t.len(), MAX_PAIRS);
        let now = T + 1 + MAX_PAIRS as u64 + 500;
        assert_eq!(t.check(A, "anna", now), Verdict::Wait { ms: 900_000 - (now - T) });
    }

    #[test]
    fn huge_counts_do_not_overflow() {
        let t = Throttle::new(Limits {
            delay_after: 0,
            lock_after: u32::MAX,
            ..limits()
        });
        fail(&t, A, "anna", 200, T);
        assert_eq!(t.check(A, "anna", T), Verdict::Wait { ms: 30_000 });

        // Times near the end of the range, and a clock read behind the latest failure.
        let t = Throttle::new(Limits {
            lock_after: 1,
            lock_ms: u64::MAX,
            ..limits()
        });
        fail(&t, A, "anna", 1, u64::MAX - 10);
        assert_eq!(t.check(A, "anna", u64::MAX - 10), Verdict::Wait { ms: 10 });
        assert_eq!(t.check(A, "anna", u64::MAX), Verdict::Go);
        assert_eq!(t.check(A, "anna", 0), Verdict::Wait { ms: u64::MAX });
    }

    #[test]
    fn the_throttle_can_be_shared_between_threads() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<Throttle>();
    }
}

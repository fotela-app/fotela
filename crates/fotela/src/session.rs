//! Who is logged in. In memory only: a restart logs everyone out.

use fotela_protocol::AccountId;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

/// Sessions one account may hold at once.
const PER_ACCOUNT: usize = 10;
/// Sessions the table holds at once.
const IN_ALL: usize = 1000;
/// Length of a token: 32 bytes as lower-case hexadecimal.
const TOKEN_LEN: usize = 64;

/// One session. The token is not here: the table is keyed by its hash.
struct Session {
    account: AccountId,
    /// The `now_ms` of the last use.
    last_ms: u64,
    /// Order of the last use, so the least recently used is defined when times are equal.
    last_seq: u64,
}

#[derive(Default)]
struct Table {
    by_hash: HashMap<[u8; 32], Session>,
    next_seq: u64,
}

impl Table {
    fn tick(&mut self) -> u64 {
        self.next_seq += 1;
        self.next_seq
    }

    /// The key of the least recently used session among those `pick` accepts.
    fn least_recent(&self, pick: impl Fn(&Session) -> bool) -> Option<[u8; 32]> {
        self.by_hash
            .iter()
            .filter(|(_, s)| pick(s))
            .min_by_key(|(_, s)| (s.last_ms, s.last_seq))
            .map(|(key, _)| *key)
    }
}

pub struct Sessions {
    table: Mutex<Table>,
    idle_ms: u64,
}

impl Sessions {
    /// `idle_ms`: a session not used for this long is gone.
    pub fn new(idle_ms: u64) -> Self {
        Sessions {
            table: Mutex::new(Table::default()),
            idle_ms,
        }
    }

    /// A new session for `account`; returns its token: 64 lower-case hexadecimal characters
    /// (32 bytes from `getrandom::fill`). `now_ms` is any clock that never goes back.
    pub fn create(&self, account: &AccountId, now_ms: u64) -> String {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("the system has a source of randomness");
        let token = hex(&bytes);
        let new_key = key_of(&token);

        let mut table = self.lock();
        let idle_ms = self.idle_ms;
        table.by_hash.retain(|_, s| !expired(s, now_ms, idle_ms));
        if table.by_hash.values().filter(|s| &s.account == account).count() >= PER_ACCOUNT
            && let Some(key) = table.least_recent(|s| &s.account == account)
        {
            table.by_hash.remove(&key);
        }
        if table.by_hash.len() >= IN_ALL
            && let Some(key) = table.least_recent(|_| true)
        {
            table.by_hash.remove(&key);
        }
        let last_seq = table.tick();
        table.by_hash.insert(
            new_key,
            Session {
                account: account.clone(),
                last_ms: now_ms,
                last_seq,
            },
        );
        token
    }

    /// The account of the session `token` names, if it is still valid; counts as a use of it.
    pub fn find(&self, token: &str, now_ms: u64) -> Option<AccountId> {
        if !well_formed(token) {
            return None;
        }
        let key = key_of(token);
        let mut table = self.lock();
        let session = table.by_hash.get(&key)?;
        if expired(session, now_ms, self.idle_ms) {
            table.by_hash.remove(&key);
            return None;
        }
        let last_seq = table.tick();
        let session = table.by_hash.get_mut(&key)?;
        // Two request threads may read the clock in one order and take the lock in the other;
        // the later use must not be moved back by the earlier one.
        session.last_ms = session.last_ms.max(now_ms);
        session.last_seq = last_seq;
        Some(session.account.clone())
    }

    /// End one session. Unknown tokens are ignored.
    pub fn end(&self, token: &str) {
        if !well_formed(token) {
            return;
        }
        let key = key_of(token);
        self.lock().by_hash.remove(&key);
    }

    /// End every session of `account`, except the one `keep` names (if any).
    pub fn end_account(&self, account: &AccountId, keep: Option<&str>) {
        let keep = keep.filter(|t| well_formed(t)).map(key_of);
        self.lock()
            .by_hash
            .retain(|key, s| &s.account != account || Some(*key) == keep);
    }

    /// How many sessions are held (for tests).
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lock().by_hash.len()
    }

    fn lock(&self) -> MutexGuard<'_, Table> {
        // A holder that panicked leaves a usable table: it is valid between any two map operations.
        self.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The stored keys, so a test can check that no token is among them.
    #[cfg(test)]
    fn keys(&self) -> Vec<[u8; 32]> {
        self.lock().by_hash.keys().copied().collect()
    }
}

/// True when the last use of `session` is more than `idle_ms` before `now_ms`.
fn expired(session: &Session, now_ms: u64, idle_ms: u64) -> bool {
    now_ms.saturating_sub(session.last_ms) > idle_ms
}

/// True for exactly 64 characters of `0-9a-f`; anything else is not looked up.
fn well_formed(token: &str) -> bool {
    token.len() == TOKEN_LEN && token.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn key_of(token: &str) -> [u8; 32] {
    *blake3::hash(token.as_bytes()).as_bytes()
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[usize::from(b >> 4)] as char);
        out.push(DIGITS[usize::from(b & 15)] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const IDLE: u64 = 1_000;

    fn account(n: u128) -> AccountId {
        AccountId::from_u128(n)
    }

    #[test]
    fn sessions_can_be_shared_between_threads() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<Sessions>();
    }

    #[test]
    fn a_token_is_64_hex_characters_and_no_two_are_alike() {
        let sessions = Sessions::new(IDLE);
        let mut seen = HashSet::new();
        for i in 0..1000 {
            // One account each, so the per-account cap drops nothing.
            let token = sessions.create(&account(i), 0);
            assert_eq!(token.len(), 64);
            assert!(token.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
            assert!(seen.insert(token), "a token came out twice");
        }
        assert_eq!(seen.len(), 1000);
    }

    #[test]
    fn a_session_is_found_by_its_token_and_by_nothing_else() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let token = sessions.create(&alice, 0);
        let other = sessions.create(&account(2), 0);
        assert_eq!(sessions.find(&token, 1), Some(alice.clone()));
        assert_ne!(sessions.find(&other, 1), Some(alice.clone()));

        let mut changed = token.clone().into_bytes();
        changed[10] = if changed[10] == b'0' { b'1' } else { b'0' };
        let changed = String::from_utf8(changed).unwrap();
        let wrong = "0".repeat(64);
        let huge = "a".repeat(1 << 20);
        for candidate in [wrong.as_str(), &changed, &token.to_uppercase(), "", &huge] {
            assert_eq!(sessions.find(candidate, 1), None);
        }
        // The near misses ended nothing.
        assert_eq!(sessions.find(&token, 2), Some(alice));
    }

    #[test]
    fn a_session_idle_for_too_long_is_gone() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let token = sessions.create(&alice, 100);
        assert_eq!(sessions.find(&token, 100 + IDLE), Some(alice.clone()));
        // The use above moved the last use to 100 + IDLE.
        assert_eq!(sessions.find(&token, 100 + 2 * IDLE + 1), None);
        assert_eq!(sessions.len(), 0);
        // Gone for good, even at a time that would have been in range.
        assert_eq!(sessions.find(&token, 100), None);

        let fresh = sessions.create(&alice, 5_000);
        assert_eq!(sessions.find(&fresh, 5_000 + IDLE + 1), None);
    }

    #[test]
    fn using_a_session_keeps_it_alive() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let token = sessions.create(&alice, 0);
        for step in 1..=20 {
            assert_eq!(sessions.find(&token, step * IDLE), Some(alice.clone()));
        }
        assert_eq!(sessions.len(), 1);
    }

    #[test]
    fn ending_a_session_ends_only_that_one() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let first = sessions.create(&alice, 0);
        let second = sessions.create(&alice, 0);
        let bob = sessions.create(&account(2), 0);
        sessions.end(&first);
        sessions.end("not a token");
        sessions.end(&"f".repeat(64));
        assert_eq!(sessions.find(&first, 1), None);
        assert_eq!(sessions.find(&second, 1), Some(alice));
        assert_eq!(sessions.find(&bob, 1), Some(account(2)));
        assert_eq!(sessions.len(), 2);
    }

    #[test]
    fn ending_an_account_ends_all_its_sessions_and_no_one_elses() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let bob = account(2);
        let alices: Vec<String> = (0..3).map(|_| sessions.create(&alice, 0)).collect();
        let bobs: Vec<String> = (0..2).map(|_| sessions.create(&bob, 0)).collect();
        sessions.end_account(&alice, None);
        for token in &alices {
            assert_eq!(sessions.find(token, 1), None);
        }
        for token in &bobs {
            assert_eq!(sessions.find(token, 1), Some(bob.clone()));
        }
        assert_eq!(sessions.len(), 2);
    }

    #[test]
    fn ending_an_account_can_keep_the_session_that_asked() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let bob = account(2);
        let asking = sessions.create(&alice, 0);
        let others: Vec<String> = (0..3).map(|_| sessions.create(&alice, 0)).collect();
        let bobs = sessions.create(&bob, 0);
        sessions.end_account(&alice, Some(&asking));
        assert_eq!(sessions.find(&asking, 1), Some(alice));
        for token in &others {
            assert_eq!(sessions.find(token, 1), None);
        }
        assert_eq!(sessions.find(&bobs, 1), Some(bob.clone()));

        // Keeping a session of another account does not keep it from being ended.
        sessions.end_account(&bob, Some(&asking));
        assert_eq!(sessions.find(&bobs, 2), None);
        assert_eq!(sessions.len(), 1);
    }

    #[test]
    fn an_eleventh_session_of_one_account_replaces_its_least_recently_used() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let bob = sessions.create(&account(2), 0);
        let tokens: Vec<String> = (0..10).map(|i| sessions.create(&alice, i)).collect();
        // The oldest by creation is used again, so the second one is now the least recently used.
        assert_eq!(sessions.find(&tokens[0], 20), Some(alice.clone()));
        let eleventh = sessions.create(&alice, 30);
        assert_eq!(sessions.len(), 11);
        assert_eq!(sessions.find(&tokens[1], 31), None);
        assert_eq!(sessions.find(&tokens[0], 31), Some(alice.clone()));
        for token in &tokens[2..] {
            assert_eq!(sessions.find(token, 31), Some(alice.clone()));
        }
        assert_eq!(sessions.find(&eleventh, 31), Some(alice));
        assert_eq!(sessions.find(&bob, 31), Some(account(2)));
    }

    #[test]
    fn the_table_never_holds_more_than_a_thousand() {
        let sessions = Sessions::new(u64::MAX);
        let first = sessions.create(&account(0), 0);
        let second = sessions.create(&account(1), 1);
        for i in 2..1000u64 {
            sessions.create(&account(u128::from(i)), i);
        }
        assert_eq!(sessions.len(), 1000);
        // Using the first makes the second the least recently used of all.
        assert!(sessions.find(&first, 1000).is_some());
        let newest = sessions.create(&account(5000), 1001);
        assert_eq!(sessions.len(), 1000);
        assert_eq!(sessions.find(&second, 1002), None);
        assert!(sessions.find(&first, 1002).is_some());
        assert_eq!(sessions.find(&newest, 1002), Some(account(5000)));
        for i in 0..200u64 {
            sessions.create(&account(10_000 + u128::from(i)), 2000 + i);
        }
        assert_eq!(sessions.len(), 1000);
    }

    #[test]
    fn expired_sessions_are_dropped_before_any_cap_applies() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let old: Vec<String> = (0..10).map(|_| sessions.create(&alice, 0)).collect();
        let fresh = sessions.create(&alice, IDLE + 1);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions.find(&fresh, IDLE + 2), Some(alice));
        for token in &old {
            assert_eq!(sessions.find(token, IDLE + 2), None);
        }
    }

    #[test]
    fn a_use_reported_with_an_earlier_time_does_not_move_the_last_use_back() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let token = sessions.create(&alice, 0);
        assert_eq!(sessions.find(&token, 500), Some(alice.clone()));
        // A request thread that read the clock before the one above took the lock after it.
        assert_eq!(sessions.find(&token, 400), Some(alice.clone()));
        assert_eq!(sessions.find(&token, 500 + IDLE), Some(alice));
    }

    #[test]
    fn among_sessions_used_at_the_same_time_the_earliest_used_is_evicted_first() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let tokens: Vec<String> = (0..10).map(|_| sessions.create(&alice, 7)).collect();
        // Same time for all; the first one's use comes after every other creation.
        assert_eq!(sessions.find(&tokens[0], 7), Some(alice.clone()));
        sessions.create(&alice, 7);
        assert_eq!(sessions.find(&tokens[1], 7), None);
        for token in tokens.iter().filter(|t| *t != &tokens[1]) {
            assert_eq!(sessions.find(token, 7), Some(alice.clone()));
        }
    }

    #[test]
    fn ending_an_account_with_a_malformed_keep_ends_all_its_sessions() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let token = sessions.create(&alice, 0);
        sessions.end_account(&alice, Some(&token.to_uppercase()));
        assert_eq!(sessions.find(&token, 1), None);
        assert_eq!(sessions.len(), 0);
    }

    #[test]
    fn the_table_keeps_no_token() {
        let sessions = Sessions::new(IDLE);
        let token = sessions.create(&account(1), 0);
        let mut raw = [0u8; 32];
        for (i, byte) in raw.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&token[2 * i..2 * i + 2], 16).unwrap();
        }
        let keys = sessions.keys();
        assert_eq!(keys.len(), 1);
        for key in &keys {
            assert!(key != &raw, "the token's bytes are stored");
            assert!(key[..] != token.as_bytes()[..32], "the token's text is stored");
            assert!(key[..] != token.as_bytes()[32..], "the token's text is stored");
            assert!(key == &key_of(&token), "the key is not the token's hash");
        }
    }
}

//! Who is logged in. Kept in `db/sessions.json` beside the index, so that a restart does not log
//! everyone out; the file is a cache, and losing it costs a login and nothing else.
//!
//! A session the sign-in service opened remembers when its answer was made, on the service's clock
//! ([`ServiceTime`]). A message from that service ends the account's sessions up to the moment it
//! names and no later one, so a message that comes late, or twice, never ends a sign-in at the service
//! from after the event ([the sign-in service](../../../docs/architecture/outside-sign-in.md)).

use crate::outside::service::ServiceTime;
use fotela_core::accounts::proof_key;
use fotela_protocol::{Account, AccountId, AccountsDoc, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

/// Sessions one account may hold at once.
const PER_ACCOUNT: usize = 10;
/// Sessions the table holds at once.
const IN_ALL: usize = 1000;
/// Length of a token: 32 bytes as lower-case hexadecimal.
const TOKEN_LEN: usize = 64;
/// A use moves the kept file at most this often.
const SAVE_EVERY_MS: u64 = 60_000;
/// The version of the kept file.
const FILE_VERSION: u32 = 1;

/// The kept file, as the two things done to it. The caller builds it from the instance's
/// `KeptFile`, so that nothing here knows a path.
type Read = Box<dyn Fn() -> Result<Option<Vec<u8>>, String> + Send + Sync>;
type Replace = Box<dyn Fn(&[u8]) -> Result<(), String> + Send + Sync>;

pub struct Kept {
    read: Read,
    replace: Replace,
}

impl Kept {
    pub fn new(
        read: impl Fn() -> Result<Option<Vec<u8>>, String> + Send + Sync + 'static,
        replace: impl Fn(&[u8]) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        Kept {
            read: Box::new(read),
            replace: Box::new(replace),
        }
    }

    pub(crate) fn read(&self) -> Result<Option<Vec<u8>>, String> {
        (self.read)()
    }

    pub(crate) fn replace(&self, bytes: &[u8]) -> Result<(), String> {
        (self.replace)(bytes)
    }
}

/// One session. The token is not here: the table is keyed by its hash.
struct Session {
    account: AccountId,
    /// The `now_ms` of the last use.
    last_ms: u64,
    /// Order of the last use, so the least recently used is defined when times are equal.
    last_seq: u64,
    /// The fingerprint of how the account proved itself when the session was made.
    password: String,
    /// When the answer of the sign-in service that opened this session was made, on that service's
    /// clock; `None` for a session no answer opened (a password, a code, a phone's approval).
    made: Option<ServiceTime>,
    /// The `now_ms` at which the person proved again who they are, at the sign-in service. In memory
    /// only: a restart asks them once more.
    confirmed_ms: Option<u64>,
}

#[derive(Default)]
struct Table {
    by_hash: HashMap<[u8; 32], Session>,
    next_seq: u64,
    /// A use moved a `last_ms` since the last save.
    dirty: bool,
    /// The `now_ms` of the last save that was given one.
    saved_ms: u64,
    /// The latest moment the sign-in service said an account's sessions end, on its clock. Under
    /// this table's lock, so that no answer opens a session in between; in memory only, as an
    /// answer is bound to a question and the questions are in memory only too.
    ended: HashMap<AccountId, ServiceTime>,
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

#[derive(Serialize, Deserialize)]
struct FileDoc {
    version: u32,
    sessions: Vec<FileEntry>,
}

/// A field this version does not know is passed over, and one it knows and an older build does not
/// is left out where there is nothing to say: a build of either age reads the other's file.
#[derive(Serialize, Deserialize)]
struct FileEntry {
    hash: String,
    account: AccountId,
    last: u64,
    password: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    made: Option<ServiceTime>,
}

/// The first 16 hex characters of the account's [`proof_key`]: what a session remembers, so that a
/// password changed anywhere, or another outside id, ends it.
fn fingerprint(account: &Account) -> String {
    hex(&proof_key(account)[..8])
}

pub struct Sessions {
    table: Mutex<Table>,
    idle_ms: u64,
    file: Option<Kept>,
}

impl Sessions {
    /// `idle_ms`: a session not used for this long is gone. Nothing is kept across a restart.
    #[cfg(test)]
    pub fn new(idle_ms: u64) -> Self {
        Sessions {
            table: Mutex::new(Table::default()),
            idle_ms,
            file: None,
        }
    }

    /// The table kept in `file`, less what is no longer right: a session idle for more than
    /// `idle_ms` before `now_ms`, of an account that is gone or cannot be used, or made with
    /// another password; and what goes over the caps. A file that is missing is no sessions; one
    /// that cannot be read is no sessions too, and said so.
    pub fn load(idle_ms: u64, file: Kept, accounts: &AccountsDoc, now_ms: u64) -> Sessions {
        let mut table = Table {
            saved_ms: now_ms,
            ..Table::default()
        };
        let mut dropped = false;
        match (file.read)() {
            Ok(None) => {}
            Ok(Some(bytes)) => match serde_json::from_slice::<FileDoc>(&bytes) {
                Ok(doc) if doc.version == FILE_VERSION => {
                    let now = Timestamp::from_unix_seconds(i64::try_from(now_ms / 1000).unwrap_or(i64::MAX));
                    let mut entries = doc.sessions;
                    let total = entries.len();
                    // Most recently used first, so the caps drop the least recently used.
                    entries.sort_by_key(|e| std::cmp::Reverse(e.last));
                    let mut per_account: HashMap<AccountId, usize> = HashMap::new();
                    let mut kept = Vec::new();
                    for entry in entries {
                        let Some(key) = parse_key(&entry.hash) else { continue };
                        if now_ms.saturating_sub(entry.last) > idle_ms {
                            continue;
                        }
                        let Some(account) = accounts.accounts.iter().find(|a| a.account_id == entry.account) else {
                            continue;
                        };
                        if !fotela_core::accounts::usable(account, now) || entry.password != fingerprint(account) {
                            continue;
                        }
                        let n = per_account.entry(entry.account.clone()).or_insert(0);
                        if *n >= PER_ACCOUNT || kept.len() >= IN_ALL {
                            continue;
                        }
                        *n += 1;
                        kept.push((key, entry));
                    }
                    dropped = kept.len() != total;
                    // Oldest first, so that the order of use is the order of the file.
                    for (key, entry) in kept.into_iter().rev() {
                        let last_seq = table.tick();
                        table.by_hash.insert(
                            key,
                            Session {
                                account: entry.account,
                                last_ms: entry.last,
                                last_seq,
                                password: entry.password,
                                made: entry.made,
                                confirmed_ms: None,
                            },
                        );
                    }
                }
                _ => eprintln!("fotela: the kept sessions could not be read; everyone logs in again"),
            },
            Err(_) => eprintln!("fotela: the kept sessions could not be read; everyone logs in again"),
        }
        let sessions = Sessions {
            table: Mutex::new(table),
            idle_ms,
            file: Some(file),
        };
        if dropped {
            let mut table = sessions.lock();
            sessions.save(&mut table, None);
        }
        sessions
    }

    /// Write the table if a use has changed it since the last save.
    pub fn flush(&self) {
        let mut table = self.lock();
        if table.dirty {
            self.save(&mut table, None);
        }
    }

    /// Write the table whole. A failure is said once on standard error and is not the request's.
    /// Called with the table's lock held: the file is small.
    fn save(&self, table: &mut Table, now_ms: Option<u64>) {
        let Some(file) = &self.file else { return };
        if let Some(now_ms) = now_ms {
            table.saved_ms = now_ms;
        }
        let mut sessions: Vec<FileEntry> = table
            .by_hash
            .iter()
            .map(|(key, s)| FileEntry {
                hash: hex(key),
                account: s.account.clone(),
                last: s.last_ms,
                password: s.password.clone(),
                made: s.made,
            })
            .collect();
        sessions.sort_by(|a, b| a.hash.cmp(&b.hash));
        let doc = FileDoc {
            version: FILE_VERSION,
            sessions,
        };
        let result = serde_json::to_vec(&doc)
            .map_err(|e| e.to_string())
            .and_then(|bytes| (file.replace)(&bytes));
        // A failed save leaves the table dirty, so that `flush` tries again when `serve` stops.
        match result {
            Ok(()) => table.dirty = false,
            Err(e) => {
                table.dirty = true;
                eprintln!("fotela: cannot keep the sessions: {e}");
            }
        }
    }

    /// A new session for `account`; returns its token: 64 lower-case hexadecimal characters
    /// (32 bytes from `getrandom::fill`). `now_ms` is Unix time in milliseconds (`Auth::now_ms`),
    /// the clock the kept file's `last` is in.
    pub fn create(&self, account: &Account, now_ms: u64) -> String {
        self.open(account, now_ms, None)
            .expect("a session no answer opened is never refused")
    }

    /// A new session for `account`, which the sign-in service's answer of `made` opened. `None`
    /// when a message from that service has since ended its sessions up to that moment: an answer
    /// from before the message opens nothing, and the person signs in again.
    pub(crate) fn create_for_answer(&self, account: &Account, now_ms: u64, made: ServiceTime) -> Option<String> {
        self.open(account, now_ms, Some(made))
    }

    fn open(&self, account: &Account, now_ms: u64, made: Option<ServiceTime>) -> Option<String> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("the system has a source of randomness");
        let token = hex(&bytes);
        let new_key = key_of(&token);

        let mut table = self.lock();
        // Under the same lock as the sessions, so that there is no moment between the message and
        // this: the answer was made no later than the event it names, and opens nothing.
        if let (Some(made), Some(ended)) = (made, table.ended.get(&account.account_id))
            && made <= *ended
        {
            return None;
        }
        let idle_ms = self.idle_ms;
        table.by_hash.retain(|_, s| !expired(s, now_ms, idle_ms));
        if table.by_hash.values().filter(|s| s.account == account.account_id).count() >= PER_ACCOUNT
            && let Some(key) = table.least_recent(|s| s.account == account.account_id)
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
                account: account.account_id.clone(),
                last_ms: now_ms,
                last_seq,
                password: fingerprint(account),
                made,
                confirmed_ms: None,
            },
        );
        self.save(&mut table, Some(now_ms));
        Some(token)
    }

    /// The person behind the session that `key` ([`key_of`] its token) names has just proved again
    /// who they are. False, and nothing noted, when that session is gone, or not `account`'s as the
    /// account is now.
    pub fn confirm(&self, key: &[u8; 32], account: &Account, now_ms: u64) -> bool {
        let mut table = self.lock();
        let Some(session) = table.by_hash.get_mut(key) else {
            return false;
        };
        let its_own = session.account == account.account_id && session.password == fingerprint(account);
        if !its_own || expired(session, now_ms, self.idle_ms) {
            return false;
        }
        session.confirmed_ms = Some(now_ms);
        true
    }

    /// For how many milliseconds yet the session `token` names counts as confirmed, when a
    /// confirmation lasts `lasts_ms`; `None` when it does not.
    pub fn confirmed_for(&self, token: &str, lasts_ms: u64, now_ms: u64) -> Option<u64> {
        if !well_formed(token) {
            return None;
        }
        let at = self.lock().by_hash.get(&key_of(token))?.confirmed_ms?;
        // A clock set back since would make it last longer: it does not count then.
        let gone = now_ms.checked_sub(at)?;
        lasts_ms.checked_sub(gone).filter(|left| *left > 0)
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
        let moved = now_ms > session.last_ms;
        session.last_ms = session.last_ms.max(now_ms);
        session.last_seq = last_seq;
        let account = session.account.clone();
        if moved {
            table.dirty = true;
            if now_ms.saturating_sub(table.saved_ms) > SAVE_EVERY_MS {
                self.save(&mut table, Some(now_ms));
            }
        }
        Some(account)
    }

    /// End one session. Unknown tokens are ignored.
    pub fn end(&self, token: &str) {
        if !well_formed(token) {
            return;
        }
        let key = key_of(token);
        let mut table = self.lock();
        if table.by_hash.remove(&key).is_some() {
            self.save(&mut table, None);
        }
    }

    /// End every session of `account`, except the one `keep` names (if any).
    pub fn end_account(&self, account: &AccountId, keep: Option<&str>) {
        let keep = keep.filter(|t| well_formed(t)).map(key_of);
        let mut table = self.lock();
        let before = table.by_hash.len();
        table.by_hash.retain(|key, s| &s.account != account || Some(*key) == keep);
        if table.by_hash.len() != before {
            self.save(&mut table, None);
        }
    }

    /// The sign-in service says that `account`'s sessions ended at `at`, on its own clock: end
    /// every one of them that an answer no later than that opened, and every one that no answer
    /// opened, and let no answer from before `at` open another. The bar only rises, so a message
    /// that comes late, or twice, leaves a sign-in from after the event alone.
    pub(crate) fn ended_at_service(&self, account: &AccountId, at: ServiceTime) {
        let mut table = self.lock();
        let highest = table.ended.entry(account.clone()).or_insert(at);
        *highest = (*highest).max(at);
        let before = table.by_hash.len();
        table
            .by_hash
            .retain(|_, s| &s.account != account || s.made.is_some_and(|made| made > at));
        if table.by_hash.len() != before {
            self.save(&mut table, None);
        }
    }

    /// The latest moment the sign-in service said `account`'s sessions end, on its clock; `None`
    /// when no message about it has come since `serve` started. A live code for a phone and an
    /// approval that waits keep it, and are dead once it has changed.
    pub(crate) fn ended_at(&self, account: &AccountId) -> Option<ServiceTime> {
        self.lock().ended.get(account).copied()
    }

    /// `account`'s password was changed by the person behind the session `keep`: end every other
    /// session of it, and give the one kept the new password's fingerprint, so that it is still
    /// right at the next start.
    pub fn password_changed(&self, account: &Account, keep: Option<&str>) {
        let keep = keep.filter(|t| well_formed(t)).map(key_of);
        let mut table = self.lock();
        table
            .by_hash
            .retain(|key, s| s.account != account.account_id || Some(*key) == keep);
        if let Some(session) = keep.and_then(|key| table.by_hash.get_mut(&key))
            && session.account == account.account_id
        {
            session.password = fingerprint(account);
        }
        self.save(&mut table, None);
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

    /// A table kept in `file`, empty (for tests).
    #[cfg(test)]
    fn kept_in(idle_ms: u64, file: Kept) -> Self {
        Sessions {
            table: Mutex::new(Table::default()),
            idle_ms,
            file: Some(file),
        }
    }
}

fn parse_key(hash: &str) -> Option<[u8; 32]> {
    if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut key = [0u8; 32];
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hash[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(key)
}

/// True when the last use of `session` is more than `idle_ms` before `now_ms`.
fn expired(session: &Session, now_ms: u64, idle_ms: u64) -> bool {
    now_ms.saturating_sub(session.last_ms) > idle_ms
}

/// True for exactly 64 characters of `0-9a-f`; anything else is not looked up.
fn well_formed(token: &str) -> bool {
    token.len() == TOKEN_LEN && token.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn key_of(token: &str) -> [u8; 32] {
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

    fn person(id: &AccountId) -> Account {
        Account {
            account_id: id.clone(),
            login: "person".into(),
            name: "Person".into(),
            role: fotela_protocol::Role::Member,
            password: "$argon2id$v=19$m=64,t=1,p=1$c2FsdHNhbHQ$aGFzaGhhc2g".into(),
            disabled: false,
            created: Timestamp::from_unix_seconds(0),
            grants: Vec::new(),
            ends: None,
            invitation: None,
            left: Vec::new(),
            outside_id: None,
            removed: false,
            seen_shared: None,
            extra: Default::default(),
        }
    }

    fn doc(accounts: Vec<Account>) -> AccountsDoc {
        AccountsDoc {
            v: fotela_protocol::ACCOUNTS_VERSION,
            accounts,
            devices: Vec::new(),
            groups: Vec::new(),
            extra: Default::default(),
        }
    }

    /// The sessions file holds it: another one would sign everybody out at an update.
    #[test]
    fn what_a_session_remembers_of_a_password_is_what_it_has_always_been() {
        let person = person(&account(1));
        let hash = blake3::hash(person.password.as_bytes());
        assert_eq!(fingerprint(&person), hash.to_hex()[..16]);
    }

    #[test]
    fn a_confirmation_is_of_one_session_and_of_the_account_as_it_is_and_ends() {
        let sessions = Sessions::new(IDLE);
        let mut anna = person(&account(1));
        anna.password = "outside".into();
        anna.outside_id = Some("user-0001".into());
        let (token, other) = (sessions.create(&anna, 0), sessions.create(&anna, 0));
        assert_eq!(sessions.confirmed_for(&token, 100, 0), None);
        assert!(sessions.confirm(&key_of(&token), &anna, 10));
        assert_eq!(sessions.confirmed_for(&token, 100, 10), Some(100));
        assert_eq!(sessions.confirmed_for(&token, 100, 109), Some(1));
        assert_eq!(sessions.confirmed_for(&token, 100, 110), None);
        assert_eq!(sessions.confirmed_for(&token, 100, 9), None, "the clock was set back");
        assert_eq!(sessions.confirmed_for(&other, 100, 10), None);

        let ben = person(&account(2));
        assert!(!sessions.confirm(&key_of(&other), &ben, 10), "not his session");
        let mut moved = anna.clone();
        moved.outside_id = Some("user-0002".into());
        assert!(!sessions.confirm(&key_of(&other), &moved, 10), "tied to another id since");
        assert!(!sessions.confirm(&key_of(&other), &anna, IDLE + 1), "not used for too long");
        sessions.end(&other);
        assert!(!sessions.confirm(&key_of(&other), &anna, 10), "ended");
    }

    /// A kept file in memory: what was last written, and what `read` answers.
    #[derive(Clone, Default)]
    struct Memory(std::sync::Arc<Mutex<Option<Vec<u8>>>>);

    impl Memory {
        fn kept(&self) -> Kept {
            let (a, b) = (self.clone(), self.clone());
            Kept::new(
                move || Ok(a.0.lock().unwrap().clone()),
                move |bytes| {
                    *b.0.lock().unwrap() = Some(bytes.to_vec());
                    Ok(())
                },
            )
        }

        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone().unwrap_or_default()).unwrap()
        }
    }

    #[test]
    fn a_token_is_64_hex_characters_and_no_two_are_alike() {
        let sessions = Sessions::new(IDLE);
        let mut seen = HashSet::new();
        for i in 0..1000 {
            // One account each, so the per-account cap drops nothing.
            let token = sessions.create(&person(&account(i)), 0);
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
        let token = sessions.create(&person(&alice), 0);
        let other = sessions.create(&person(&account(2)), 0);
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
        let token = sessions.create(&person(&alice), 100);
        assert_eq!(sessions.find(&token, 100 + IDLE), Some(alice.clone()));
        // The use above moved the last use to 100 + IDLE.
        assert_eq!(sessions.find(&token, 100 + 2 * IDLE + 1), None);
        assert_eq!(sessions.len(), 0);
        // Gone for good, even at a time that would have been in range.
        assert_eq!(sessions.find(&token, 100), None);

        let fresh = sessions.create(&person(&alice), 5_000);
        assert_eq!(sessions.find(&fresh, 5_000 + IDLE + 1), None);
    }

    #[test]
    fn using_a_session_keeps_it_alive() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let token = sessions.create(&person(&alice), 0);
        for step in 1..=20 {
            assert_eq!(sessions.find(&token, step * IDLE), Some(alice.clone()));
        }
        assert_eq!(sessions.len(), 1);
    }

    #[test]
    fn ending_a_session_ends_only_that_one() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let first = sessions.create(&person(&alice), 0);
        let second = sessions.create(&person(&alice), 0);
        let bob = sessions.create(&person(&account(2)), 0);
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
        let alices: Vec<String> = (0..3).map(|_| sessions.create(&person(&alice), 0)).collect();
        let bobs: Vec<String> = (0..2).map(|_| sessions.create(&person(&bob), 0)).collect();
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
        let asking = sessions.create(&person(&alice), 0);
        let others: Vec<String> = (0..3).map(|_| sessions.create(&person(&alice), 0)).collect();
        let bobs = sessions.create(&person(&bob), 0);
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
        let bob = sessions.create(&person(&account(2)), 0);
        let tokens: Vec<String> = (0..10).map(|i| sessions.create(&person(&alice), i)).collect();
        // The oldest by creation is used again, so the second one is now the least recently used.
        assert_eq!(sessions.find(&tokens[0], 20), Some(alice.clone()));
        let eleventh = sessions.create(&person(&alice), 30);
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
        let first = sessions.create(&person(&account(0)), 0);
        let second = sessions.create(&person(&account(1)), 1);
        for i in 2..1000u64 {
            sessions.create(&person(&account(u128::from(i))), i);
        }
        assert_eq!(sessions.len(), 1000);
        // Using the first makes the second the least recently used of all.
        assert!(sessions.find(&first, 1000).is_some());
        let newest = sessions.create(&person(&account(5000)), 1001);
        assert_eq!(sessions.len(), 1000);
        assert_eq!(sessions.find(&second, 1002), None);
        assert!(sessions.find(&first, 1002).is_some());
        assert_eq!(sessions.find(&newest, 1002), Some(account(5000)));
        for i in 0..200u64 {
            sessions.create(&person(&account(10_000 + u128::from(i))), 2000 + i);
        }
        assert_eq!(sessions.len(), 1000);
    }

    #[test]
    fn expired_sessions_are_dropped_before_any_cap_applies() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let old: Vec<String> = (0..10).map(|_| sessions.create(&person(&alice), 0)).collect();
        let fresh = sessions.create(&person(&alice), IDLE + 1);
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
        let token = sessions.create(&person(&alice), 0);
        assert_eq!(sessions.find(&token, 500), Some(alice.clone()));
        // A request thread that read the clock before the one above took the lock after it.
        assert_eq!(sessions.find(&token, 400), Some(alice.clone()));
        assert_eq!(sessions.find(&token, 500 + IDLE), Some(alice));
    }

    #[test]
    fn among_sessions_used_at_the_same_time_the_earliest_used_is_evicted_first() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let tokens: Vec<String> = (0..10).map(|_| sessions.create(&person(&alice), 7)).collect();
        // Same time for all; the first one's use comes after every other creation.
        assert_eq!(sessions.find(&tokens[0], 7), Some(alice.clone()));
        sessions.create(&person(&alice), 7);
        assert_eq!(sessions.find(&tokens[1], 7), None);
        for token in tokens.iter().filter(|t| *t != &tokens[1]) {
            assert_eq!(sessions.find(token, 7), Some(alice.clone()));
        }
    }

    #[test]
    fn ending_an_account_with_a_malformed_keep_ends_all_its_sessions() {
        let sessions = Sessions::new(IDLE);
        let alice = account(1);
        let token = sessions.create(&person(&alice), 0);
        sessions.end_account(&alice, Some(&token.to_uppercase()));
        assert_eq!(sessions.find(&token, 1), None);
        assert_eq!(sessions.len(), 0);
    }

    #[test]
    fn the_table_keeps_no_token() {
        let sessions = Sessions::new(IDLE);
        let token = sessions.create(&person(&account(1)), 0);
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

    #[test]
    fn the_kept_file_holds_no_token() {
        let memory = Memory::default();
        let sessions = Sessions::kept_in(IDLE, memory.kept());
        let token = sessions.create(&person(&account(1)), 0);
        let text = memory.text();
        assert!(!text.contains(&token), "the token is in the file");
        assert!(text.contains(&hex(&key_of(&token))));
        assert!(text.contains(r#""version":1"#));
        assert!(!text.contains("argon2"), "the password hash is in the file");
    }

    /// The number is a field of its own and is left out where there is none, so a build that does
    /// not know it reads this file, and this build reads that build's.
    #[test]
    fn the_kept_file_says_when_an_answer_was_made_and_a_field_it_does_not_know_is_passed_over() {
        let memory = Memory::default();
        let sessions = Sessions::kept_in(IDLE, memory.kept());
        let person = person(&account(1));
        sessions.create(&person, 0);
        sessions
            .create_for_answer(&person, 0, ServiceTime::of(1_700_000_000.0))
            .unwrap();
        let text = memory.text();
        assert!(text.contains(r#""version":1"#), "another version is read as damaged by both");
        assert_eq!(
            text.matches(r#""made":"#).count(),
            1,
            "only an answer's session has one: {text}"
        );
        assert!(text.contains(r#""made":1700000000000"#), "{text}");

        let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
        for entry in file["sessions"].as_array_mut().unwrap() {
            entry["from_a_later_build"] = serde_json::json!("passed over");
        }
        let later = Memory(std::sync::Arc::new(Mutex::new(Some(file.to_string().into_bytes()))));
        let read = Sessions::load(IDLE, later.kept(), &doc(vec![person]), 0);
        assert_eq!(read.len(), 2);
    }

    #[test]
    fn a_message_from_the_service_ends_the_sessions_up_to_the_moment_it_names() {
        let sessions = Sessions::kept_in(IDLE, Memory::default().kept());
        let person = person(&account(1));
        let early = sessions.create_for_answer(&person, 10, ServiceTime::of(100.0)).unwrap();
        let same = sessions.create_for_answer(&person, 10, ServiceTime::of(200.0)).unwrap();
        let late = sessions.create_for_answer(&person, 10, ServiceTime::of(300.0)).unwrap();
        let no_answer = sessions.create(&person, 10);
        let mut somebody = person.clone();
        somebody.account_id = account(2);
        let other = sessions.create_for_answer(&somebody, 10, ServiceTime::of(100.0)).unwrap();

        sessions.ended_at_service(&account(1), ServiceTime::of(200.0));

        assert_eq!(sessions.find(&early, 10), None, "made before the event");
        assert_eq!(sessions.find(&same, 10), None, "made at the event");
        assert!(sessions.find(&late, 10).is_some(), "made after the event");
        assert_eq!(sessions.find(&no_answer, 10), None, "nothing says when it was made");
        assert!(sessions.find(&other, 10).is_some(), "another account's");
    }

    #[test]
    fn an_answer_from_before_a_message_opens_nothing_and_the_moment_it_names_only_rises() {
        let sessions = Sessions::kept_in(IDLE, Memory::default().kept());
        let person = person(&account(1));
        sessions.ended_at_service(&account(1), ServiceTime::of(200.0));
        assert_eq!(sessions.ended_at(&account(1)), Some(ServiceTime::of(200.0)));
        assert_eq!(sessions.ended_at(&account(2)), None);

        assert_eq!(sessions.create_for_answer(&person, 10, ServiceTime::of(100.0)), None);
        assert_eq!(sessions.create_for_answer(&person, 10, ServiceTime::of(200.0)), None);
        let after = sessions.create_for_answer(&person, 10, ServiceTime::of(300.0));
        assert!(after.is_some(), "the answer was made after the event");

        // A message about an earlier moment leaves the bar and that session where they are.
        sessions.ended_at_service(&account(1), ServiceTime::of(100.0));
        assert_eq!(sessions.ended_at(&account(1)), Some(ServiceTime::of(200.0)));
        assert_eq!(sessions.len(), 1);
        // And a password is nothing to it: that account was never named.
        assert!(sessions.create(&person, 10).len() == 64);
    }

    #[test]
    fn a_damaged_file_loads_as_no_sessions() {
        for bytes in [&b"not json"[..], b"{\"version\":2,\"sessions\":[]}", b""] {
            let memory = Memory(std::sync::Arc::new(Mutex::new(Some(bytes.to_vec()))));
            let sessions = Sessions::load(IDLE, memory.kept(), &doc(vec![person(&account(1))]), 0);
            assert_eq!(sessions.len(), 0);
        }
        let missing = Sessions::load(IDLE, Memory::default().kept(), &doc(vec![]), 0);
        assert_eq!(missing.len(), 0);
    }

    #[test]
    fn a_changed_password_drops_the_session_at_load() {
        let memory = Memory::default();
        let mut alice = person(&account(1));
        let first = Sessions::kept_in(IDLE, memory.kept());
        let token = first.create(&alice, 10);

        let same = Sessions::load(IDLE, memory.kept(), &doc(vec![alice.clone()]), 20);
        assert_eq!(same.find(&token, 20), Some(account(1)));

        alice.password = "$argon2id$v=19$m=64,t=1,p=1$b3RoZXI$b3RoZXJoYXNo".into();
        let changed = Sessions::load(IDLE, memory.kept(), &doc(vec![alice.clone()]), 20);
        assert_eq!(changed.find(&token, 20), None);
        assert_eq!(changed.len(), 0);
        // What was dropped is not kept either.
        assert!(memory.text().contains(r#""sessions":[]"#));

        let mut disabled = person(&account(1));
        let again = Sessions::kept_in(IDLE, memory.kept());
        let token = again.create(&disabled, 30);
        disabled.disabled = true;
        let gone = Sessions::load(IDLE, memory.kept(), &doc(vec![disabled]), 31);
        assert_eq!(gone.find(&token, 31), None);
    }

    #[test]
    fn the_session_that_changed_its_password_is_still_kept_at_the_next_start() {
        let memory = Memory::default();
        let mut alice = person(&account(1));
        let sessions = Sessions::kept_in(IDLE, memory.kept());
        let asking = sessions.create(&alice, 10);
        let other = sessions.create(&alice, 10);
        let bob = person(&account(2));
        let bobs = sessions.create(&bob, 10);

        alice.password = "$argon2id$v=19$m=64,t=1,p=1$b3RoZXI$b3RoZXJoYXNo".into();
        sessions.password_changed(&alice, Some(&asking));
        assert_eq!(sessions.find(&other, 11), None);

        let again = Sessions::load(IDLE, memory.kept(), &doc(vec![alice, bob]), 20);
        assert_eq!(again.find(&asking, 20), Some(account(1)));
        assert_eq!(again.find(&other, 20), None);
        assert_eq!(again.find(&bobs, 20), Some(account(2)));
    }

    #[test]
    fn a_save_that_failed_is_tried_again_by_flush() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let memory = Memory::default();
        let failing = std::sync::Arc::new(AtomicBool::new(false));
        let kept = {
            let (read, write, failing) = (memory.clone(), memory.clone(), failing.clone());
            Kept::new(
                move || Ok(read.0.lock().unwrap().clone()),
                move |bytes| {
                    if failing.load(Ordering::SeqCst) {
                        return Err("the disk is full".into());
                    }
                    *write.0.lock().unwrap() = Some(bytes.to_vec());
                    Ok(())
                },
            )
        };
        let sessions = Sessions::kept_in(IDLE, kept);
        let alice = person(&account(1));
        let token = sessions.create(&alice, 0);
        assert_eq!(memory.text().matches("\"hash\"").count(), 1);

        failing.store(true, Ordering::SeqCst);
        sessions.end(&token);
        assert_eq!(memory.text().matches("\"hash\"").count(), 1, "the failed save wrote");

        failing.store(false, Ordering::SeqCst);
        sessions.flush();
        assert_eq!(memory.text().matches("\"hash\"").count(), 0, "the logout was not kept");
    }

    #[test]
    fn ending_a_session_saves_at_once() {
        let memory = Memory::default();
        let sessions = Sessions::kept_in(IDLE, memory.kept());
        let alice = person(&account(1));
        let first = sessions.create(&alice, 0);
        let second = sessions.create(&alice, 0);
        assert_eq!(memory.text().matches("\"hash\"").count(), 2);
        sessions.end(&first);
        assert_eq!(memory.text().matches("\"hash\"").count(), 1);
        sessions.end_account(&account(1), Some(&second));
        assert_eq!(memory.text().matches("\"hash\"").count(), 1);
        sessions.end_account(&account(1), None);
        assert_eq!(memory.text().matches("\"hash\"").count(), 0);
    }
}

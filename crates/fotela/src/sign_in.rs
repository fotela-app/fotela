//! Browsers waiting to be signed in by a phone (OpenSpec phone-sign-in). In memory only:
//! a restart forgets them. No code or secret is kept in clear, only their hashes.

use crate::auth::Identity;
use crate::interim::Peer;
use crate::login::{bad_request, client_addr, from_https, session_opened, too_many};
use crate::outside::service::ServiceTime;
use crate::serve::{App, Failure, Message, code, only_keys};
use crate::throttle::Verdict;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State as Shared};
use axum::http::header;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::accounts::{proof_key, usable};
use fotela_protocol::{AccountId, Timestamp};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::Notify;

/// What a code starts with: `si1_` and 64 lower-case hex characters (32 random bytes).
pub const CODE_PREFIX: &str = "si1_";

/// Requests the table holds at once.
const IN_ALL: usize = 200;
/// Requests in state `Waiting` one address may hold at once.
const PER_ADDRESS: usize = 5;
/// Longest a browser's name is kept, in bytes.
const BROWSER_MAX: usize = 200;
/// Length of a secret, and of what follows the prefix of a code: 32 bytes as hexadecimal.
const HEX_LEN: usize = 64;

enum State {
    Waiting,
    Approved(Approved),
    Refused,
    Taken,
}

/// What a phone's approval gives the browser that waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approved {
    pub account: AccountId,
    /// The account's [`proof_key`] when the phone approved: a password set since shuts the browser
    /// out.
    pub proof: [u8; 32],
    /// The sign-in service's last message about the account then
    /// ([`crate::session::Sessions::ended_at`]). One that came since shuts it out too, for
    /// `proof_key` does not change when a password changes there.
    pub ended_at: Option<ServiceTime>,
}

/// One request. Neither the code nor the secret is here: the table is keyed by the code's hash.
struct Request {
    secret_key: [u8; 32],
    number: u8,
    choices: [u8; 3],
    browser: String,
    address: IpAddr,
    started_ms: u64,
    ends_ms: u64,
    /// Order of the start, so the oldest is defined when times are equal.
    seq: u64,
    state: State,
    notify: Arc<Notify>,
}

#[derive(Default)]
struct Table {
    by_code: HashMap<[u8; 32], Request>,
    next_seq: u64,
}

impl Table {
    fn oldest(&self, pick: impl Fn(&Request) -> bool) -> Option<[u8; 32]> {
        self.by_code
            .iter()
            .filter(|(_, r)| pick(r))
            .min_by_key(|(_, r)| (r.started_ms, r.seq))
            .map(|(key, _)| *key)
    }

    fn drop_ended(&mut self, now_ms: u64) {
        self.by_code.retain(|_, r| now_ms < r.ends_ms);
    }

    /// The key of the live request the secret names.
    fn by_secret(&self, secret: &str) -> Option<[u8; 32]> {
        if !hex_of_len(secret, HEX_LEN) {
            return None;
        }
        let key = key_of(secret);
        self.by_code.iter().find(|(_, r)| r.secret_key == key).map(|(k, _)| *k)
    }
}

pub struct SignIns {
    table: Mutex<Table>,
    life_ms: u64,
}

pub struct Started {
    /// `si1_` and 64 hex characters.
    pub code: String,
    /// 64 hex characters (32 random bytes), the browser's alone.
    pub secret: String,
    /// 10 to 99.
    pub number: u8,
    /// `now_ms` plus the life of a request.
    pub ends_ms: u64,
}

pub struct Asking {
    /// The User-Agent given to `start`, cut to at most 200 bytes on a character boundary.
    pub browser: String,
    pub address: IpAddr,
    pub started_ms: u64,
    /// The number and two other different numbers in 10 to 99, in random order.
    pub choices: [u8; 3],
}

#[derive(Debug, PartialEq, Eq)]
pub enum Approval {
    Approved,
    WrongNumber,
    Unknown,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Waited {
    Approved(Approved),
    Refused,
    Waiting,
    Unknown,
}

impl SignIns {
    /// `life_ms`: how long a request waits for a phone.
    pub fn new(life_ms: u64) -> Self {
        SignIns {
            table: Mutex::new(Table::default()),
            life_ms,
        }
    }

    /// A new request for a browser at `address`.
    pub fn start(&self, browser: &str, address: IpAddr, now_ms: u64) -> Started {
        let code = format!("{CODE_PREFIX}{}", hex(&random_bytes()));
        let secret = hex(&random_bytes());
        let number = draw_number(&[]);
        let second = draw_number(&[number]);
        let third = draw_number(&[number, second]);
        let mut choices = [number, second, third];
        for i in (1..3).rev() {
            choices.swap(i, usize::from(random_byte()) % (i + 1));
        }
        let ends_ms = now_ms.saturating_add(self.life_ms);

        let mut table = self.lock();
        table.drop_ended(now_ms);
        let waiting_here = |r: &Request| r.address == address && matches!(r.state, State::Waiting);
        if table.by_code.values().filter(|r| waiting_here(r)).count() >= PER_ADDRESS
            && let Some(key) = table.oldest(waiting_here)
        {
            table.by_code.remove(&key);
        }
        if table.by_code.len() >= IN_ALL
            && let Some(key) = table.oldest(|_| true)
        {
            table.by_code.remove(&key);
        }
        table.next_seq += 1;
        let seq = table.next_seq;
        table.by_code.insert(
            key_of(&code),
            Request {
                secret_key: key_of(&secret),
                number,
                choices,
                browser: cut(browser, BROWSER_MAX).to_string(),
                address,
                started_ms: now_ms,
                ends_ms,
                seq,
                state: State::Waiting,
                notify: Arc::new(Notify::new()),
            },
        );
        Started {
            code,
            secret,
            number,
            ends_ms,
        }
    }

    /// What a phone is asked, for a live request still waiting.
    pub fn look(&self, code: &str, now_ms: u64) -> Option<Asking> {
        if !well_formed_code(code) {
            return None;
        }
        let mut table = self.lock();
        table.drop_ended(now_ms);
        let request = table.by_code.get(&key_of(code))?;
        if !matches!(request.state, State::Waiting) {
            return None;
        }
        Some(Asking {
            browser: request.browser.clone(),
            address: request.address,
            started_ms: request.started_ms,
            choices: request.choices,
        })
    }

    /// The right number approves as `approved` says, a wrong one refuses. A session is given only
    /// while what the approval hangs on is still so when the browser collects it.
    pub fn approve(&self, code: &str, approved: &Approved, number: u8, now_ms: u64) -> Approval {
        if !well_formed_code(code) {
            return Approval::Unknown;
        }
        let mut table = self.lock();
        table.drop_ended(now_ms);
        let Some(request) = table.by_code.get_mut(&key_of(code)) else {
            return Approval::Unknown;
        };
        if !matches!(request.state, State::Waiting) {
            return Approval::Unknown;
        }
        let answer = if request.number == number {
            request.state = State::Approved(approved.clone());
            Approval::Approved
        } else {
            request.state = State::Refused;
            Approval::WrongNumber
        };
        request.notify.notify_waiters();
        answer
    }

    /// A live waiting request becomes refused; true when that happened.
    pub fn refuse(&self, code: &str, now_ms: u64) -> bool {
        if !well_formed_code(code) {
            return false;
        }
        let mut table = self.lock();
        table.drop_ended(now_ms);
        let Some(request) = table.by_code.get_mut(&key_of(code)) else {
            return false;
        };
        if !matches!(request.state, State::Waiting) {
            return false;
        }
        request.state = State::Refused;
        request.notify.notify_waiters();
        true
    }

    /// The state of the request the browser's secret names. An approval is given once.
    pub fn poll(&self, secret: &str, now_ms: u64) -> Waited {
        let mut table = self.lock();
        table.drop_ended(now_ms);
        let Some(key) = table.by_secret(secret) else {
            return Waited::Unknown;
        };
        let Some(request) = table.by_code.get_mut(&key) else {
            return Waited::Unknown;
        };
        match &request.state {
            State::Waiting => Waited::Waiting,
            State::Approved(approved) => {
                let approved = approved.clone();
                request.state = State::Taken;
                Waited::Approved(approved)
            }
            State::Refused => {
                table.by_code.remove(&key);
                Waited::Refused
            }
            State::Taken => Waited::Unknown,
        }
    }

    /// Like `poll`, but while the answer is `Waiting` holds on for a change, for at most
    /// `longest` and not past the request's end.
    pub async fn wait(&self, secret: &str, now_ms: impl Fn() -> u64, longest: Duration) -> Waited {
        let deadline = tokio::time::Instant::now() + longest;
        loop {
            let found = {
                let mut table = self.lock();
                table.drop_ended(now_ms());
                table
                    .by_secret(secret)
                    .and_then(|key| table.by_code.get(&key))
                    .map(|r| (r.notify.clone(), r.ends_ms))
            };
            let Some((notify, ends_ms)) = found else {
                return Waited::Unknown;
            };
            // Registered before the poll, so a wake-up after it is not lost.
            let notified = notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let answer = self.poll(secret, now_ms());
            if answer != Waited::Waiting {
                return answer;
            }
            let until_end = Duration::from_millis(ends_ms.saturating_sub(now_ms()));
            let until_deadline = deadline.saturating_duration_since(tokio::time::Instant::now());
            let hold = until_end.min(until_deadline);
            if hold.is_zero() {
                return if until_deadline.is_zero() {
                    Waited::Waiting
                } else {
                    self.poll(secret, now_ms())
                };
            }
            let _ = tokio::time::timeout(hold, notified).await;
        }
    }

    /// Drop every approval of `account` that no browser has collected yet, for a message from the
    /// sign-in service that ends the person's sessions. A request still waiting is nobody's.
    pub fn drop_approvals(&self, account: &AccountId) {
        let mut table = self.lock();
        table
            .by_code
            .retain(|_, r| !matches!(&r.state, State::Approved(a) if &a.account == account));
    }

    /// Drop the request the secret names.
    pub fn cancel(&self, secret: &str) {
        let mut table = self.lock();
        if let Some(key) = table.by_secret(secret) {
            table.by_code.remove(&key);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Table> {
        // A holder that panicked leaves a usable table: it is valid between any two map operations.
        self.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The stored keys and secret keys, so a test can check that no code or secret is among them.
    #[cfg(test)]
    fn keys(&self) -> Vec<[u8; 32]> {
        let table = self.lock();
        table
            .by_code
            .iter()
            .flat_map(|(code_key, r)| [*code_key, r.secret_key])
            .collect()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.lock().by_code.len()
    }
}

/// `text` cut to at most `max` bytes, on a character boundary.
fn cut(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn well_formed_code(code: &str) -> bool {
    code.strip_prefix(CODE_PREFIX).is_some_and(|rest| hex_of_len(rest, HEX_LEN))
}

/// True for exactly `len` characters of `0-9a-f`.
fn hex_of_len(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn random_bytes() -> [u8; 32] {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the system has a source of randomness");
    bytes
}

fn random_byte() -> u8 {
    let mut byte = [0u8; 1];
    getrandom::fill(&mut byte).expect("the system has a source of randomness");
    byte[0]
}

/// A number in 10 to 99 that is not in `not`: a byte modulo 90 plus 10, drawn again on a clash
/// (and above 179, so no number is likelier than another).
fn draw_number(not: &[u8]) -> u8 {
    loop {
        let byte = random_byte();
        if byte >= 180 {
            continue;
        }
        let number = byte % 90 + 10;
        if !not.contains(&number) {
            return number;
        }
    }
}

pub(crate) fn key_of(text: &str) -> [u8; 32] {
    *blake3::hash(text.as_bytes()).as_bytes()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[usize::from(b >> 4)] as char);
        out.push(DIGITS[usize::from(b & 15)] as char);
    }
    out
}

/// The throttle's login part for unknown codes and secrets: no login name can be it.
const SIGN_IN_KEY: &str = "\u{0}sign-in";
/// The throttle's login part for starts, apart from `SIGN_IN_KEY`: a burst of starts slows
/// further starts, never the wait of the browser that made the last one, nor the phone that
/// answers it from the same address (a home's one public address).
const START_KEY: &str = "\u{0}sign-in-start";
/// The one answer for a code or secret that is unknown, used or ended.
const DEAD: &str = "this sign-in does not work";

pub(crate) fn answer(status: StatusCode, body: serde_json::Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

fn dead(app: &App, addr: IpAddr) -> Response {
    app.login.throttle.failed(addr, SIGN_IN_KEY, app.auth.now_ms());
    let mut response = Failure(StatusCode::NOT_FOUND, DEAD.into()).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
}

/// The answer that makes the address wait, when it must.
fn throttled(app: &App, addr: IpAddr) -> Option<Response> {
    match app.login.throttle.check(addr, SIGN_IN_KEY, app.auth.now_ms()) {
        Verdict::Wait { ms } => Some(too_many(ms)),
        Verdict::Go => None,
    }
}

pub(crate) fn object(body: &[u8], keys: &[&str]) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let serde_json::Value::Object(object) = value else {
        return Err("the body is not a JSON object".into());
    };
    only_keys(&object, keys)?;
    Ok(object)
}

fn text(object: &serde_json::Map<String, serde_json::Value>, name: &str) -> Result<String, String> {
    match object.get(name) {
        Some(serde_json::Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(format!("\"{name}\" is not a string")),
        None => Err(format!("\"{name}\" is missing")),
    }
}

pub(crate) fn at(ms: u64) -> Timestamp {
    Timestamp::from_unix_seconds(i64::try_from(ms / 1000).unwrap_or(i64::MAX))
}

/// `POST /api/v1/sign-in` `{}`: a browser starts a request; the code, the secret and the number
/// are answered here and nowhere else.
pub(crate) async fn start(
    Shared(app): Shared<Arc<App>>,
    ConnectInfo(Peer { addr: peer, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(message) = object(&body, &[]) {
        return bad_request(message);
    }
    let addr = client_addr(&app, peer, &headers);
    let now = app.auth.now_ms();
    if let Verdict::Wait { ms } = app.login.throttle.check(addr, START_KEY, now) {
        return too_many(ms);
    }
    app.login.throttle.failed(addr, START_KEY, now);
    let browser = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    let started = app.sign_ins.start(browser, addr, now);
    answer(
        StatusCode::CREATED,
        serde_json::json!({
            "code": started.code,
            "secret": started.secret,
            "number": started.number,
            "ends": at(started.ends_ms),
        }),
    )
}

/// `POST /api/v1/sign-in/wait` `{"secret"}`: held while nothing happens; a session when approved.
pub(crate) async fn wait(
    Shared(app): Shared<Arc<App>>,
    ConnectInfo(Peer { addr: peer, local, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let secret = match object(&body, &["secret"]).and_then(|o| text(&o, "secret")) {
        Ok(secret) => secret,
        Err(message) => return bad_request(message),
    };
    let addr = client_addr(&app, peer, &headers);
    if let Some(wait) = throttled(&app, addr) {
        return wait;
    }
    let held = Duration::from_millis(app.sign_in_wait_ms);
    match app.sign_ins.wait(&secret, || app.auth.now_ms(), held).await {
        Waited::Approved(approved) => {
            let (id, approved_with) = (approved.account, approved.proof);
            let now = app.auth.now_ms();
            let doc = app.auth.accounts();
            let account = doc
                .accounts
                .iter()
                .find(|a| a.account_id == id)
                .filter(|a| usable(a, crate::auth::now()))
                // A password set since the approval (a reset to shut someone out) ends it too.
                .filter(|a| proof_key(a) == approved_with);
            let Some(account) = account else {
                return dead(&app, addr);
            };
            let token = app.auth.sessions().create(account, now);
            // As a login does: a disabling, an end, a removal or a new password written between
            // the read above and `create` has already ended the account's sessions, but not this
            // one, made after: end it too. A message from the sign-in service that ends the
            // person's sessions is read here as well, for it leaves `proof_key` as it was, and
            // reading it after the session is made leaves no moment for one to arrive in.
            let current = app.auth.accounts();
            let still = current.accounts.iter().find(|a| a.account_id == id);
            let as_approved = approved.ended_at == app.auth.sessions().ended_at(&id);
            if !as_approved || !still.is_some_and(|a| usable(a, crate::auth::now()) && proof_key(a) == approved_with) {
                app.auth.sessions().end(&token);
                return dead(&app, addr);
            }
            app.login.throttle.succeeded(addr, SIGN_IN_KEY);
            app.login.throttle.succeeded(addr, START_KEY);
            session_opened(&app, account, &token, from_https(&headers), local.port())
        }
        Waited::Waiting => answer(StatusCode::ACCEPTED, serde_json::json!({ "state": "waiting" })),
        Waited::Refused => Failure(
            StatusCode::FORBIDDEN,
            Message::coded(code::REFUSED, "the phone did not approve this sign-in"),
        )
        .into_response(),
        Waited::Unknown => dead(&app, addr),
    }
}

/// `POST /api/v1/sign-in/cancel` `{"secret"}`: the browser gives up; always 204.
pub(crate) async fn cancel(Shared(app): Shared<Arc<App>>, body: Bytes) -> Response {
    let secret = match object(&body, &["secret"]).and_then(|o| text(&o, "secret")) {
        Ok(secret) => secret,
        Err(message) => return bad_request(message),
    };
    app.sign_ins.cancel(&secret);
    crate::login::no_content(None)
}

/// `POST /api/v1/sign-in/look` `{"code"}`: what the phone is asked, with the three numbers.
pub(crate) async fn look(
    Shared(app): Shared<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(Peer { addr: peer, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let code = match object(&body, &["code"]).and_then(|o| text(&o, "code")) {
        Ok(code) => code,
        Err(message) => return bad_request(message),
    };
    let Identity::Account(_) = identity else {
        return bad_request("log in to look at a sign-in".into());
    };
    let addr = client_addr(&app, peer, &headers);
    if let Some(wait) = throttled(&app, addr) {
        return wait;
    }
    match app.sign_ins.look(&code, app.auth.now_ms()) {
        Some(asking) => answer(
            StatusCode::OK,
            serde_json::json!({
                "browser": asking.browser,
                "address": asking.address.to_string(),
                "started": at(asking.started_ms),
                "choices": asking.choices,
            }),
        ),
        None => dead(&app, addr),
    }
}

/// The guard's own answer, for a request that was let in and whose session or phone is gone since.
pub(crate) fn logged_out() -> Response {
    Failure(StatusCode::UNAUTHORIZED, "log in first".into()).into_response()
}

/// `POST /api/v1/sign-in/approve` `{"code", "answer": "yes", "number"}` or `{"code", "answer": "no"}`.
pub(crate) async fn approve(
    Shared(app): Shared<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(Peer { addr: peer, local, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let parsed = object(&body, &["code", "answer", "number"]).and_then(|o| {
        let code = text(&o, "code")?;
        match (text(&o, "answer")?.as_str(), o.get("number")) {
            ("yes", Some(number)) => {
                let number = number
                    .as_u64()
                    .and_then(|n| u8::try_from(n).ok())
                    .ok_or("\"number\" is not a number from 10 to 99")?;
                Ok((code, Some(number)))
            }
            ("yes", None) => Err("\"number\" is missing".to_string()),
            ("no", None) => Ok((code, None)),
            ("no", Some(_)) => Err("\"number\" goes with \"yes\" only".to_string()),
            _ => Err("\"answer\" is \"yes\" or \"no\"".to_string()),
        }
    });
    let (code, number) = match parsed {
        Ok(parsed) => parsed,
        Err(message) => return bad_request(message),
    };
    let Identity::Account(account) = identity else {
        return bad_request("log in to approve a sign-in".into());
    };
    let addr = client_addr(&app, peer, &headers);
    if let Some(wait) = throttled(&app, addr) {
        return wait;
    }
    let now = app.auth.now_ms();
    let approved = Approved {
        proof: proof_key(&account),
        ended_at: app.auth.sessions().ended_at(&account.account_id),
        account: account.account_id.clone(),
    };
    if !app.auth.still(&headers, local.port(), &account.account_id) {
        return logged_out();
    }
    match number {
        Some(number) => match app.sign_ins.approve(&code, &approved, number, now) {
            Approval::Approved => crate::login::no_content(None),
            Approval::WrongNumber => Failure(
                StatusCode::FORBIDDEN,
                Message::coded(code::WRONG_NUMBER, "that is not the number the browser shows"),
            )
            .into_response(),
            Approval::Unknown => dead(&app, addr),
        },
        None if app.sign_ins.refuse(&code, now) => crate::login::no_content(None),
        None => dead(&app, addr),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const LIFE: u64 = 1_000;

    fn account(n: u128) -> AccountId {
        AccountId::from_u128(n)
    }

    fn address(n: u8) -> IpAddr {
        IpAddr::from([10, 0, 0, n])
    }

    /// What a phone of account `n` approves with, and what the browser then collects.
    fn approved(n: u128) -> Approved {
        Approved {
            account: account(n),
            proof: key_of("p"),
            ended_at: None,
        }
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn a_started_request_holds_no_code_or_secret_in_clear() {
        let table = SignIns::new(LIFE);
        let started = table.start("Firefox", address(1), 0);
        assert!(started.code.starts_with(CODE_PREFIX));
        assert_eq!(started.code.len(), CODE_PREFIX.len() + 64);
        assert_eq!(started.secret.len(), 64);
        assert!((10..=99).contains(&started.number));
        assert_eq!(started.ends_ms, LIFE);
        let raw = |text: &str| -> [u8; 32] {
            let mut out = [0u8; 32];
            for (i, byte) in out.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap();
            }
            out
        };
        let code_bytes = raw(&started.code[CODE_PREFIX.len()..]);
        let secret_bytes = raw(&started.secret);
        let keys = table.keys();
        assert_eq!(keys.len(), 2);
        for key in &keys {
            for clear in [&code_bytes, &secret_bytes] {
                assert!(key != clear, "a code or secret's bytes are stored");
            }
            for text in [&started.code, &started.secret] {
                assert!(key[..] != text.as_bytes()[..32], "text is stored");
                assert!(key[..] != text.as_bytes()[text.len() - 32..], "text is stored");
            }
        }
        assert!(keys.contains(&key_of(&started.code)));
        assert!(keys.contains(&key_of(&started.secret)));
    }

    #[test]
    fn the_right_number_approves_and_the_waiter_gets_the_account_once() {
        let table = SignIns::new(LIFE);
        let started = table.start("Firefox", address(1), 0);
        assert_eq!(table.poll(&started.secret, 1), Waited::Waiting);
        let approval = table.approve(&started.code, &approved(7), started.number, 2);
        assert_eq!(approval, Approval::Approved);
        assert_eq!(table.poll(&started.secret, 3), Waited::Approved(approved(7)));
        assert_eq!(table.poll(&started.secret, 4), Waited::Unknown);
    }

    #[test]
    fn a_message_from_the_service_drops_that_accounts_approvals_and_leaves_the_rest() {
        let table = SignIns::new(LIFE);
        let mine = table.start("Firefox", address(1), 0);
        let somebody = table.start("Safari", address(2), 0);
        let waiting = table.start("Chrome", address(3), 0);
        table.approve(&mine.code, &approved(7), mine.number, 1);
        table.approve(&somebody.code, &approved(8), somebody.number, 1);

        table.drop_approvals(&account(7));

        assert_eq!(table.poll(&mine.secret, 2), Waited::Unknown, "the approval is gone");
        assert_eq!(table.poll(&somebody.secret, 2), Waited::Approved(approved(8)));
        assert_eq!(table.poll(&waiting.secret, 2), Waited::Waiting, "nobody's yet");
    }

    #[test]
    fn a_wrong_number_refuses_and_the_right_one_then_finds_nothing() {
        let table = SignIns::new(LIFE);
        let started = table.start("Firefox", address(1), 0);
        let wrong = if started.number == 10 { 11 } else { 10 };
        assert_eq!(table.approve(&started.code, &approved(7), wrong, 1), Approval::WrongNumber);
        assert_eq!(
            table.approve(&started.code, &approved(7), started.number, 2),
            Approval::Unknown
        );
        assert_eq!(table.poll(&started.secret, 3), Waited::Refused);
        assert_eq!(table.poll(&started.secret, 4), Waited::Unknown);
    }

    #[test]
    fn looking_offers_three_different_numbers_one_of_them_the_requests() {
        let table = SignIns::new(LIFE);
        let long = "é".repeat(300);
        for n in 0..50u8 {
            let started = table.start(&long, address(n), 5);
            let first = table.look(&started.code, 6).unwrap();
            let again = table.look(&started.code, 7).unwrap();
            assert_eq!(first.choices, again.choices);
            assert!(first.choices.contains(&started.number));
            assert!(first.choices.iter().all(|c| (10..=99).contains(c)));
            let [a, b, c] = first.choices;
            assert!(a != b && b != c && a != c);
            assert!(first.browser.len() <= 200 && first.browser.chars().all(|c| c == 'é'));
            assert_eq!(first.address, address(n));
            assert_eq!(first.started_ms, 5);
        }
        assert!(table.look("si1_nothing", 6).is_none());
        assert!(table.look(&format!("si1_{}", "0".repeat(64)), 6).is_none());
    }

    #[test]
    fn looking_does_not_approve() {
        let table = SignIns::new(LIFE);
        let started = table.start("Firefox", address(1), 0);
        assert!(table.look(&started.code, 1).is_some());
        assert!(table.look(&started.code, 2).is_some());
        assert_eq!(table.poll(&started.secret, 3), Waited::Waiting);
    }

    #[test]
    fn a_request_ends_after_its_life() {
        let table = SignIns::new(LIFE);
        let started = table.start("Firefox", address(1), 100);
        assert!(table.look(&started.code, 100 + LIFE - 1).is_some());
        assert!(table.look(&started.code, 100 + LIFE).is_none());
        assert_eq!(table.poll(&started.secret, 100 + LIFE), Waited::Unknown);
        let second = table.start("Firefox", address(1), 100);
        assert_eq!(
            table.approve(&second.code, &approved(1), second.number, 100 + LIFE),
            Approval::Unknown
        );
        assert!(!table.refuse(&second.code, 100 + LIFE));
        assert_eq!(table.len(), 0);
    }

    #[test]
    fn the_sixth_waiting_request_of_an_address_drops_its_oldest() {
        let table = SignIns::new(u64::MAX / 2);
        let other = table.start("Firefox", address(2), 0);
        let started: Vec<Started> = (0..5).map(|i| table.start("Firefox", address(1), 10 + i)).collect();
        assert!(table.look(&started[0].code, 20).is_some());
        let sixth = table.start("Firefox", address(1), 30);
        assert!(table.look(&started[0].code, 31).is_none());
        assert_eq!(table.poll(&started[0].secret, 31), Waited::Unknown);
        for kept in &started[1..] {
            assert!(table.look(&kept.code, 31).is_some());
        }
        assert!(table.look(&sixth.code, 31).is_some());
        assert!(table.look(&other.code, 31).is_some());
        assert_eq!(table.len(), 6);
    }

    #[test]
    fn the_table_never_holds_more_than_two_hundred() {
        let table = SignIns::new(u64::MAX / 2);
        let first = table.start("Firefox", address(0), 0);
        for i in 1..300u32 {
            let [_, _, c, d] = i.to_be_bytes();
            table.start("Firefox", IpAddr::from([10, 1, c, d]), u64::from(i));
        }
        assert_eq!(table.len(), 200);
        assert!(table.look(&first.code, 1000).is_none());
    }

    #[test]
    fn the_code_alone_cannot_take_the_session() {
        let table = SignIns::new(LIFE);
        let started = table.start("Firefox", address(1), 0);
        assert_eq!(
            table.approve(&started.code, &approved(7), started.number, 1),
            Approval::Approved
        );
        assert_eq!(table.poll(&started.code, 2), Waited::Unknown);
        assert_eq!(table.poll(&started.code[CODE_PREFIX.len()..], 2), Waited::Unknown);
        assert_eq!(table.poll(&started.secret, 3), Waited::Approved(approved(7)));
    }

    #[test]
    fn a_waiter_wakes_as_soon_as_the_phone_approves() {
        let runtime = runtime();
        runtime.block_on(async {
            let table = Arc::new(SignIns::new(60_000));
            let started = table.start("Firefox", address(1), 0);
            let clock = Instant::now();
            let waiter = {
                let table = table.clone();
                let secret = started.secret.clone();
                tokio::spawn(async move {
                    let now = || u64::try_from(clock.elapsed().as_millis()).unwrap();
                    table.wait(&secret, now, Duration::from_secs(10)).await
                })
            };
            tokio::time::sleep(Duration::from_millis(50)).await;
            let now = u64::try_from(clock.elapsed().as_millis()).unwrap();
            assert_eq!(
                table.approve(&started.code, &approved(3), started.number, now),
                Approval::Approved
            );
            let answer = waiter.await.unwrap();
            assert_eq!(answer, Waited::Approved(approved(3)));
            assert!(clock.elapsed() < Duration::from_secs(1));
        });
    }

    #[test]
    fn a_waiter_answers_waiting_after_the_longest_time() {
        let runtime = runtime();
        runtime.block_on(async {
            let table = SignIns::new(60_000);
            let started = table.start("Firefox", address(1), 0);
            let clock = Instant::now();
            let now = || u64::try_from(clock.elapsed().as_millis()).unwrap();
            let answer = table.wait(&started.secret, now, Duration::from_millis(100)).await;
            assert_eq!(answer, Waited::Waiting);
            assert!(clock.elapsed() >= Duration::from_millis(100));
            assert!(clock.elapsed() < Duration::from_secs(5));
        });
    }

    #[test]
    fn a_cancelled_request_is_unknown() {
        let table = SignIns::new(LIFE);
        let started = table.start("Firefox", address(1), 0);
        table.cancel(&started.secret);
        assert_eq!(table.poll(&started.secret, 1), Waited::Unknown);
        assert!(table.look(&started.code, 1).is_none());
        assert_eq!(
            table.approve(&started.code, &approved(1), started.number, 1),
            Approval::Unknown
        );
        table.cancel("not a secret");
    }
}

//! One-time codes that log a phone in (OpenSpec add-a-phone): a person signed in on the page
//! gets a code, and the phone that reads it is logged in as that account, with nothing typed.
//! In memory only: a restart forgets them. No code is kept in clear, only its hash.
//!
//! The phone trades the code at `POST /api/v1/devices` ([`crate::devices::issue`]).

use crate::auth::Identity;
use crate::interim::Peer;
use crate::listening::Reach;
use crate::login::{bad_request, no_content};
use crate::origin::Origin;
use crate::outside::service::ServiceTime;
use crate::serve::{App, Failure, Message, code};
use crate::sign_in::{answer, at, hex, key_of, logged_out, object, random_bytes};
use axum::Extension;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use fotela_core::accounts::proof_key;
use fotela_protocol::AccountId;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};

/// What a code starts with: `pc1_` and 64 lower-case hex characters (32 random bytes).
const CODE_PREFIX: &str = "pc1_";

/// A live code; the table is keyed by its BLAKE3 hash.
struct Live {
    account: AccountId,
    /// The account's [`proof_key`] when it asked: the device is added only while it is still the
    /// account's (`NewDevice::verified`).
    proof: [u8; 32],
    /// The sign-in service's last message about the account when it asked
    /// ([`crate::session::Sessions::ended_at`]). A message that came since makes the code dead,
    /// even once a phone has taken it: `proof_key` does not change when a password changes there.
    ended_at: Option<ServiceTime>,
    ends_ms: u64,
}

/// What a phone that sends a live code gets: whose it is, and what it still hangs on.
#[derive(Debug, PartialEq, Eq)]
pub struct Taken {
    pub account: AccountId,
    pub proof: [u8; 32],
    pub ended_at: Option<ServiceTime>,
}

/// The live codes, at most one per account.
pub struct DeviceCodes {
    by_code: Mutex<HashMap<[u8; 32], Live>>,
    life_ms: u64,
}

/// A code just made. No `Debug`: this is the one place that has it in clear.
pub struct Made {
    /// `pc1_` and 64 hex characters.
    pub code: String,
    pub ends_ms: u64,
}

impl DeviceCodes {
    /// `life_ms`: how long a code waits for a phone.
    pub fn new(life_ms: u64) -> Self {
        DeviceCodes {
            by_code: Mutex::new(HashMap::new()),
            life_ms,
        }
    }

    /// A new code for `account`, whose [`proof_key`] is `proof` and whose last message from the
    /// sign-in service is `ended_at`; it replaces the account's last code.
    pub fn make(&self, account: &AccountId, proof: [u8; 32], ended_at: Option<ServiceTime>, now_ms: u64) -> Made {
        let code = format!("{CODE_PREFIX}{}", hex(&random_bytes()));
        let ends_ms = now_ms.saturating_add(self.life_ms);
        let mut live = self.lock();
        live.retain(|_, l| now_ms < l.ends_ms && &l.account != account);
        live.insert(
            key_of(&code),
            Live {
                account: account.clone(),
                proof,
                ended_at,
                ends_ms,
            },
        );
        Made { code, ends_ms }
    }

    /// What a live code was made with. The code is used up: of two that take it at once, one gets it.
    pub fn take(&self, code: &str, now_ms: u64) -> Option<Taken> {
        let live = self.lock().remove(&key_of(code))?;
        let taken = Taken {
            account: live.account,
            proof: live.proof,
            ended_at: live.ended_at,
        };
        (now_ms < live.ends_ms).then_some(taken)
    }

    /// Drop the account's live code, when it has one.
    pub fn cancel(&self, account: &AccountId) {
        self.lock().retain(|_, l| &l.account != account);
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<[u8; 32], Live>> {
        // A holder that panicked leaves a usable table: it is valid between any two map operations.
        self.by_code.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The throttle's login part for unknown codes: no login name can be it.
pub(crate) const CODE_KEY: &str = "\u{0}device-code";

/// The one answer for a code that is unknown, used, cancelled or ended, or whose account changed
/// its password, was tied to another outside id or was disabled since, or whose sign-in service has
/// said that its sessions end since; counted against the address.
pub(crate) fn dead(app: &App, addr: IpAddr) -> Response {
    app.login.throttle.failed(addr, CODE_KEY, app.auth.now_ms());
    Failure(StatusCode::NOT_FOUND, "this code does not work".into()).into_response()
}

/// The address a phone is given: the page's own, `asked`, or, when that is a loopback address (or
/// a program asks, which has none), the first https one the server was told it is reached by, else
/// the first of any kind. The share address is not among them: only guests are answered there.
fn address(asked: Option<&str>, reach: &Reach) -> Option<String> {
    // The guard checks the `Origin` of a session, not of a device token.
    let own = asked
        .and_then(|origin| Origin::parse(origin).ok())
        .filter(|origin| !origin.loopback && reach.origins.contains(&origin.text));
    let named = || reach.setting.origins.iter().filter(|origin| !origin.loopback);
    own.as_ref()
        .or_else(|| named().find(|origin| origin.https))
        .or_else(|| named().next())
        .map(|origin| origin.text.clone())
}

/// `POST /api/v1/devices/code` `{}`: a one-time code that logs a phone in as the account that
/// asks. The code is answered here and nowhere else.
pub(crate) async fn make(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(Peer { local, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(message) = object(&body, &[]) {
        return bad_request(message);
    }
    let Identity::Account(account) = identity else {
        return bad_request("log in to add a phone".into());
    };
    let asked = headers.get(header::ORIGIN).and_then(|origin| origin.to_str().ok());
    let Some(origin) = address(asked, &app.reach()) else {
        return Failure(
            StatusCode::CONFLICT,
            Message::coded(
                code::NO_ADDRESS,
                "phones cannot reach this server yet: it has no address besides this computer's own",
            ),
        )
        .into_response();
    };
    let ended_at = app.auth.sessions().ended_at(&account.account_id);
    if !app.auth.still(&headers, local.port(), &account.account_id) {
        return logged_out();
    }
    let made = app
        .device_codes
        .make(&account.account_id, proof_key(&account), ended_at, app.auth.now_ms());
    answer(
        StatusCode::CREATED,
        serde_json::json!({ "code": made.code, "origin": origin, "ends": at(made.ends_ms) }),
    )
}

/// `POST /api/v1/devices/code/cancel` `{}`: end the live code of the account that asks; 204
/// whether or not there was one.
pub(crate) async fn cancel(State(app): State<Arc<App>>, Extension(identity): Extension<Identity>, body: Bytes) -> Response {
    if let Err(message) = object(&body, &[]) {
        return bad_request(message);
    }
    if let Identity::Account(account) = identity {
        app.device_codes.cancel(&account.account_id);
    }
    no_content(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listening::{Listening, Source, Sources};

    const LIFE: u64 = 1_000;

    fn account(n: u128) -> AccountId {
        AccountId::from_u128(n)
    }

    const P: [u8; 32] = [1; 32];
    const Q: [u8; 32] = [2; 32];

    fn taken(n: u128, proof: [u8; 32]) -> Option<Taken> {
        Some(Taken {
            account: account(n),
            proof,
            ended_at: None,
        })
    }

    #[test]
    fn a_code_is_taken_once_with_its_account_and_proof_key() {
        let codes = DeviceCodes::new(LIFE);
        let made = codes.make(&account(1), P, None, 100);
        let rest = made.code.strip_prefix("pc1_").unwrap();
        assert!(rest.len() == 64 && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        assert_eq!(made.ends_ms, 100 + LIFE);
        assert!(codes.take(rest, 101).is_none(), "the prefix is part of the code");
        assert_eq!(codes.take(&made.code, 101), taken(1, P));
        assert_eq!(codes.take(&made.code, 102), None);
    }

    /// `devices::issue` compares it with the account's latest, and adds no phone when it has moved.
    #[test]
    fn a_code_gives_back_the_services_last_message_when_it_was_made() {
        let codes = DeviceCodes::new(LIFE);
        let event = Some(ServiceTime::of(200.0));
        let made = codes.make(&account(1), P, event, 100);
        assert_eq!(codes.take(&made.code, 101).map(|t| t.ended_at), Some(event));
    }

    #[test]
    fn of_many_that_take_a_code_at_once_one_gets_it() {
        let codes = DeviceCodes::new(LIFE);
        for _ in 0..50 {
            let made = codes.make(&account(1), P, None, 0);
            let together = std::sync::Barrier::new(4);
            let got: usize = std::thread::scope(|scope| {
                let takers: Vec<_> = (0..4)
                    .map(|_| {
                        scope.spawn(|| {
                            together.wait();
                            usize::from(codes.take(&made.code, 1).is_some())
                        })
                    })
                    .collect();
                takers.into_iter().map(|t| t.join().unwrap()).sum()
            });
            assert_eq!(got, 1);
        }
    }

    #[test]
    fn a_code_ends_after_its_life() {
        let codes = DeviceCodes::new(LIFE);
        let made = codes.make(&account(1), P, None, 100);
        assert_eq!(codes.take(&made.code, 100 + LIFE), None);
        let made = codes.make(&account(1), P, None, 100);
        assert_eq!(codes.take(&made.code, 100 + LIFE - 1), taken(1, P));
    }

    #[test]
    fn a_second_code_replaces_the_first_of_that_account_and_no_one_elses() {
        let codes = DeviceCodes::new(LIFE);
        let first = codes.make(&account(1), P, None, 0);
        let other = codes.make(&account(2), Q, None, 0);
        let second = codes.make(&account(1), P, None, 1);
        assert_eq!(codes.lock().len(), 2);
        assert_eq!(codes.take(&first.code, 2), None);
        assert_eq!(codes.take(&second.code, 2), taken(1, P));
        assert_eq!(codes.take(&other.code, 2), taken(2, Q));
    }

    #[test]
    fn cancelling_ends_the_code_of_that_account_alone() {
        let codes = DeviceCodes::new(LIFE);
        let annas = codes.make(&account(1), P, None, 0);
        let bens = codes.make(&account(2), Q, None, 0);
        codes.cancel(&account(1));
        codes.cancel(&account(3));
        assert_eq!(codes.take(&annas.code, 1), None);
        assert_eq!(codes.take(&bens.code, 1), taken(2, Q));
    }

    #[test]
    fn codes_that_ended_are_dropped_when_another_is_made() {
        let codes = DeviceCodes::new(LIFE);
        for n in 0..20 {
            codes.make(&account(n), P, None, 0);
        }
        assert_eq!(codes.lock().len(), 20);
        codes.make(&account(99), P, None, LIFE);
        assert_eq!(codes.lock().len(), 1);
    }

    #[test]
    fn the_table_holds_the_hash_of_a_code_and_not_the_code() {
        let codes = DeviceCodes::new(LIFE);
        let made = codes.make(&account(1), P, None, 0);
        let live = codes.lock();
        let (key, entry) = live.iter().next().unwrap();
        assert_eq!(key, blake3::hash(made.code.as_bytes()).as_bytes());
        let clear = made.code.strip_prefix(CODE_PREFIX).unwrap();
        assert_ne!(hex(key), clear, "the code's own bytes are the key");
        assert!(hex(&entry.proof) != clear && !entry.account.to_string().contains(clear));
    }

    /// A server listening on this computer that was told of `origins`.
    fn reached_by(origins: &[&str]) -> Reach {
        let listen = "127.0.0.1:8470".parse().unwrap();
        let origins: Vec<String> = origins.iter().map(|o| (*o).to_owned()).collect();
        let setting = Listening::check(listen, &origins, vec![], true, false).unwrap();
        Reach::new(setting, listen, Sources::all(Source::Saved))
    }

    #[test]
    fn a_page_at_an_address_of_the_server_is_given_that_address() {
        let reach = reached_by(&["https://photos.example", "http://nas.local:8470"]);
        for own in ["http://nas.local:8470", "https://photos.example"] {
            assert_eq!(address(Some(own), &reach).as_deref(), Some(own));
        }
    }

    #[test]
    fn a_page_at_a_loopback_address_is_given_the_first_https_address_else_the_first() {
        let both = reached_by(&["http://localhost:9000", "http://nas.local:8470", "https://photos.example"]);
        let plain = reached_by(&["http://localhost:9000", "http://nas.local:8470", "http://nas.lan:8470"]);
        let loopback = ["http://127.0.0.1:8470", "http://localhost:8470", "http://[::1]:8470"];
        for asked in loopback.map(Some).into_iter().chain([None]) {
            assert_eq!(address(asked, &both).as_deref(), Some("https://photos.example"), "{asked:?}");
            assert_eq!(address(asked, &plain).as_deref(), Some("http://nas.local:8470"), "{asked:?}");
        }
    }

    #[test]
    fn an_address_the_server_does_not_answer_to_is_never_given() {
        let reach = reached_by(&["https://photos.example"]);
        for asked in ["https://evil.example", "null", ""] {
            assert_eq!(address(Some(asked), &reach).as_deref(), Some("https://photos.example"));
        }
        for origins in [&[][..], &["http://localhost:9000", "https://127.0.0.1:9443"]] {
            assert_eq!(address(Some("http://127.0.0.1:8470"), &reached_by(origins)), None);
        }
    }
}

//! Outside sign-in: the sign-in service of `[sign_in]` in `config.toml` signs in the accounts tied to
//! an id there (`docs/architecture/outside-sign-in.md`).
//!
//! `GET /sign-in/start` sends the browser to the service with a question, and the service sends it
//! back with a signed answer, as a form (OpenID Connect's `id_token` in a `form_post`). The server
//! itself never speaks to the service: what checks the answer is in `config.toml`.
//!
//! `POST /sign-in/back` is the one route that takes another site's form. What stands in for the
//! own-page check there: the `state`, which only the service and this browser were given; the cookie,
//! which only this browser has; and the signature. A form without the first two does nothing at all.
//!
//! What was asked is held in memory only, and as hashes: a restart forgets it, and the person starts
//! again.

pub(crate) mod service;

use crate::auth::{Auth, Identity};
use crate::interim::Peer;
use crate::login::{client_addr, session_cookie};
use crate::origin::Origin;
use crate::serve::{App, Failure, Query, fail_stop};
use crate::sign_in::{hex, random_bytes};
use crate::throttle::Verdict;
use axum::Extension;
use axum::extract::rejection::FormRejection;
use axum::extract::{ConnectInfo, Form, State};
use axum::http::header::{self, HeaderValue};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use fotela_core::accounts::{by_outside_id, proof_key, usable};
use fotela_protocol::AccountId;
use serde::Deserialize;
use service::{Expected, Service, Wrong};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};

/// Questions the table holds at once.
const IN_ALL: usize = 200;
/// Questions one address may have waiting at once.
const PER_ADDRESS: usize = 5;
/// The largest form taken: a token under 8 KiB, and what goes with it.
pub(crate) const FORM_MAX: usize = 16 * 1024;
/// The throttle's login part for refused answers: no login name can be it.
const OUTSIDE_KEY: &str = "\u{0}outside";

/// The screens that ask for the password again, by the name the page gives, and where a person who
/// went to the service from there comes back to. Never an address from a request.
const SCREENS: [(&str, &str); 9] = [
    ("backup", "/settings/backup"),
    ("server", "/settings/server"),
    ("libraries", "/settings/libraries"),
    ("search", "/settings/search"),
    ("watched-folders", "/settings/watched-folders"),
    ("from-another-service", "/settings/from-another-service"),
    ("maintenance", "/settings/maintenance"),
    ("family", "/family"),
    ("welcome", "/welcome?step=photos"),
];
const HOME: &str = "/";
const LOGIN: &str = "/login";

/// How it ended when it did not sign anybody in, as the address of the page says it: the part after
/// `#` stays in the browser, and is one of these words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// The question is not one waiting for this browser: used, too old, or another browser's.
    Stale,
    /// The service answered that the person did not sign in.
    Cancelled,
    /// The answer does not hold, or is about nobody who can log in here: one word for all of it.
    Refused,
    /// Too many were refused from this address.
    Wait,
    /// The server is reached here without https, where the browser would not keep the cookie.
    Insecure,
}

impl Outcome {
    fn word(self) -> &'static str {
        match self {
            Outcome::Stale => "stale",
            Outcome::Cancelled => "cancelled",
            Outcome::Refused => "refused",
            Outcome::Wait => "wait",
            Outcome::Insecure => "insecure",
        }
    }
}

/// The session that asked to be confirmed, by the hash its table is keyed with, and whose it is.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Again {
    session: [u8; 32],
    account: AccountId,
}

/// One question that waits for its answer. The table is keyed by the hash of its `state`.
struct Asked {
    /// The hash of the cookie the browser was given.
    cookie: [u8; 32],
    nonce: [u8; 32],
    /// What the service was told this server is.
    client_id: String,
    /// The browser reached this server over https.
    https: bool,
    again: Option<Again>,
    back: &'static str,
    address: IpAddr,
    ends_ms: u64,
    /// Order of the start, so the oldest is defined when times are equal.
    seq: u64,
}

#[derive(Default)]
struct Table {
    by_state: HashMap<[u8; 32], Asked>,
    next_seq: u64,
}

/// The questions that wait for an answer; the answers wait on nothing.
pub(crate) struct Questions {
    table: Mutex<Table>,
    life_ms: u64,
}

/// What a new question is sent out with. Said to the browser, and kept nowhere.
struct Sent {
    state: String,
    nonce: String,
    cookie: String,
}

impl Questions {
    fn new(life_ms: u64) -> Self {
        Questions {
            table: Mutex::default(),
            life_ms,
        }
    }

    fn ask(&self, address: IpAddr, client_id: &str, https: bool, again: Option<Again>, back: &'static str, now_ms: u64) -> Sent {
        let sent = Sent {
            state: hex(&random_bytes()),
            nonce: hex(&random_bytes()),
            cookie: hex(&random_bytes()),
        };
        let mut table = self.lock();
        table.by_state.retain(|_, a| now_ms < a.ends_ms);
        let drop_oldest = |table: &mut Table, pick: &dyn Fn(&Asked) -> bool, most: usize| {
            let picked = || table.by_state.iter().filter(|(_, a)| pick(a));
            if picked().count() >= most
                && let Some(key) = picked().min_by_key(|(_, a)| a.seq).map(|(key, _)| *key)
            {
                table.by_state.remove(&key);
            }
        };
        drop_oldest(&mut table, &|a| a.address == address, PER_ADDRESS);
        drop_oldest(&mut table, &|_| true, IN_ALL);
        table.next_seq += 1;
        let seq = table.next_seq;
        table.by_state.insert(
            key_of(&sent.state),
            Asked {
                cookie: key_of(&sent.cookie),
                nonce: key_of(&sent.nonce),
                client_id: client_id.to_owned(),
                https,
                again,
                back,
                address,
                ends_ms: now_ms.saturating_add(self.life_ms),
                seq,
            },
        );
        sent
    }

    /// The question `state` names, which is over with this, when the browser asked it: `cookie` gives
    /// the one it has for a question asked over https, or not. Which of the two is looked for is the
    /// question's to say: over https a cookie without `__Host-` may be another site's doing. A
    /// question that another browser answers is over too: its `state` is no longer a secret.
    fn take<'a>(&self, state: &str, cookie: impl FnOnce(bool) -> Option<&'a str>, now_ms: u64) -> Option<Asked> {
        let asked = self.lock().by_state.remove(&key_of(state))?;
        let its_own = cookie(asked.https).is_some_and(|c| key_of(c) == asked.cookie);
        (now_ms < asked.ends_ms && its_own).then_some(asked)
    }

    fn lock(&self) -> MutexGuard<'_, Table> {
        // A holder that panicked leaves a usable table: it is valid between any two map operations.
        self.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The service and what waits for it: there only when `config.toml` names one.
pub(crate) struct Outside {
    pub(crate) service: Service,
    questions: Questions,
    /// How long a session counts as confirmed, in milliseconds.
    pub(crate) confirm_ms: u64,
}

impl Outside {
    pub(crate) fn new(service: Service, tuning: &fotela_core::Tuning) -> Self {
        Outside {
            service,
            questions: Questions::new(tuning.outside_life_ms),
            confirm_ms: tuning.outside_confirm_ms,
        }
    }
}

/// What this module keeps of a secret, and compares.
pub(crate) fn key_of(text: &str) -> [u8; 32] {
    *blake3::hash(text.as_bytes()).as_bytes()
}

/// The cookie that binds a question to the browser that asked it. As the session's, it is named for
/// the port. `__Host-`: it came over https from this very name, and from no other under the same domain.
fn cookie_name(https: bool, port: u16) -> String {
    format!("{}fotela_sign_in_{port}", if https { "__Host-" } else { "" })
}

/// `SameSite=None`, as the service's form comes from another site; such a cookie is only kept with
/// `Secure`, which a browser takes from http too when that is this computer.
fn cookie(https: bool, port: u16, value: &str, max_age_s: u64) -> HeaderValue {
    let name = cookie_name(https, port);
    HeaderValue::from_str(&format!(
        "{name}={value}; HttpOnly; Secure; SameSite=None; Path=/; Max-Age={max_age_s}"
    ))
    .expect("a cookie is ASCII")
}

/// The one cookie of that name a request carries; none when there are two.
fn cookie_of<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut found = (headers.get_all(header::COOKIE).iter())
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .filter(|(found, _)| *found == name)
        .map(|(_, value)| value);
    match (found.next(), found.next()) {
        (Some(value), None) => Some(value),
        _ => None,
    }
}

/// The browser goes on to `address`, with these cookies.
fn go(address: &str, cookies: impl IntoIterator<Item = HeaderValue>) -> Response {
    let mut response = StatusCode::SEE_OTHER.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    let address = HeaderValue::from_str(address).expect("an address checked at start, or one of the page's own");
    headers.insert(header::LOCATION, address);
    for cookie in cookies {
        headers.append(header::SET_COOKIE, cookie);
    }
    response
}

/// The browser goes to a page of ours that says how it ended.
fn land(path: &str, outcome: Outcome, cookies: impl IntoIterator<Item = HeaderValue>) -> Response {
    go(&format!("{path}#sign-in={}", outcome.word()), cookies)
}

/// The origin at which the browser that sent `headers` reaches this server. The guard has found the
/// `Host` to be one of the server's own; a name that is there with both schemes is taken as https.
fn origin_of(app: &App, headers: &HeaderMap) -> Option<Origin> {
    let host = headers.get(header::HOST)?.to_str().ok()?;
    let reach = app.reach();
    let at = |https| {
        (reach.origins.iter())
            .filter_map(|text| Origin::parse(text).ok())
            .find(|origin| origin.https == https && origin.host.eq_ignore_ascii_case(host))
    };
    at(true).or_else(|| at(false))
}

fn no_service() -> Response {
    Failure(StatusCode::NOT_FOUND, "not found".into()).into_response()
}

#[derive(Deserialize)]
pub(crate) struct Start {
    again: Option<String>,
    to: Option<String>,
}

/// `GET /sign-in/start[?again=1&to=<screen>]`: off to the service. `again`: a person tied to an id
/// there who is signed in here proves once more who they are, in place of the password they do not
/// have; it opens no session. Anybody else signs in.
pub(crate) async fn start(
    State(app): State<Arc<App>>,
    identity: Option<Extension<Identity>>,
    ConnectInfo(Peer { addr: peer, local, .. }): ConnectInfo<Peer>,
    Query(asked): Query<Start>,
    headers: HeaderMap,
) -> Response {
    let Some(outside) = &app.outside else {
        return no_service();
    };
    let to = asked.to.as_deref();
    let screen = SCREENS.iter().find(|(name, _)| Some(*name) == to).map(|(_, path)| *path);
    let again = match (asked.again.as_deref(), identity, Auth::token(&headers, local.port())) {
        (Some("1"), Some(Extension(Identity::Account(account))), Some(token)) if account.is_outside() => Some(Again {
            session: crate::session::key_of(token),
            account: account.account_id.clone(),
        }),
        _ => None,
    };
    let fails_at = if again.is_some() { screen.unwrap_or(HOME) } else { LOGIN };
    let Some(origin) = origin_of(&app, &headers).filter(|o| o.https || o.loopback) else {
        return land(fails_at, Outcome::Insecure, None);
    };
    let (addr, now) = (client_addr(&app, peer, &headers), app.auth.now_ms());
    // The start itself is not counted: any page can make a browser ask for this address.
    if let Verdict::Wait { .. } = app.login.throttle.check(addr, OUTSIDE_KEY, now) {
        return land(fails_at, Outcome::Wait, None);
    }
    let client_id = outside.service.client_id(&origin.text);
    let prove = again.is_some();
    let sent = (outside.questions).ask(addr, client_id, origin.https, again, screen.unwrap_or(HOME), now);
    let back = format!("{}/sign-in/back", origin.text);
    let mut question = vec![
        ("response_type", "id_token"),
        ("response_mode", "form_post"),
        ("scope", "openid"),
        ("client_id", client_id),
        ("redirect_uri", &back),
        ("state", &sent.state),
        ("nonce", &sent.nonce),
    ];
    if prove {
        question.extend([("prompt", "login"), ("max_age", "0")]);
    }
    let life_s = outside.questions.life_ms.div_ceil(1000);
    let cookie = cookie(origin.https, local.port(), &sent.cookie, life_s);
    go(&outside.service.question(&question), [cookie])
}

/// What the service has the browser send. Other fields are passed over; one of these twice is an error.
#[derive(Deserialize)]
pub(crate) struct Answer {
    state: Option<String>,
    id_token: Option<String>,
    error: Option<String>,
}

/// `POST /sign-in/back`, a form from the service's page: the person it names is signed in, or the
/// session that asked is confirmed. The browser goes on to a page of ours in every case.
pub(crate) async fn back(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer { addr: peer, local, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    answer: Result<Form<Answer>, FormRejection>,
) -> Response {
    let Some(outside) = &app.outside else {
        return no_service();
    };
    let Ok(Form(answer)) = answer else {
        return land(LOGIN, Outcome::Stale, None);
    };
    let now = app.auth.now_ms();
    let held = |https| cookie_of(&headers, &cookie_name(https, local.port()));
    // Before anything else is looked at, and not counted as a refused answer: any page can have a
    // visitor's browser send such a form, and would lock the visitor out.
    let Some(asked) = answer.state.as_deref().and_then(|s| outside.questions.take(s, held, now)) else {
        return land(LOGIN, Outcome::Stale, None);
    };
    let used = cookie(asked.https, local.port(), "", 0);
    let fails_at = if asked.again.is_some() { asked.back } else { LOGIN };
    let addr = client_addr(&app, peer, &headers);
    if let Verdict::Wait { .. } = app.login.throttle.check(addr, OUTSIDE_KEY, now) {
        return land(fails_at, Outcome::Wait, [used]);
    }
    if answer.error.is_some() {
        return land(fails_at, Outcome::Cancelled, [used]);
    }
    match taken(&app, outside, &asked, answer.id_token.as_deref(), local.port(), now) {
        Ok(session) => {
            app.login.throttle.succeeded(addr, OUTSIDE_KEY);
            go(asked.back, session.into_iter().chain([used]))
        }
        Err(wrong) => {
            app.login.throttle.failed(addr, OUTSIDE_KEY, now);
            // For whoever set the service up: a reason in our own words, with nothing of the answer.
            eprintln!("sign-in: an answer from the sign-in service was refused: {wrong}");
            land(fails_at, Outcome::Refused, [used])
        }
    }
}

/// What the service sends when a person's sessions end. Other fields are passed over, as the
/// standard says; one of these twice is an error.
#[derive(Deserialize)]
pub(crate) struct Ended {
    logout_token: Option<String>,
}

/// The answer to a message that ends sessions: nothing in its body, and never kept by a cache
/// (Back-Channel Logout 1.0 §2.8).
fn answered(status: StatusCode) -> Response {
    let mut response = status.into_response();
    (response.headers_mut()).insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// `POST /sign-in/ended`, the service's own message that a person's sessions end here: the browsers
/// signed in as the account it names are signed out, and its phones too when the message says so
/// (OpenID Connect Back-Channel Logout 1.0). The server still speaks to nobody.
///
/// 200 as well when nobody is tied to the id, as the standard asks for a person already signed out;
/// 400 with no reason in it when the message does not hold, the reason going to the log alone.
pub(crate) async fn ended(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    message: Result<Form<Ended>, FormRejection>,
) -> Response {
    let Some(outside) = &app.outside else {
        return no_service();
    };
    let refused = |wrong: Wrong| -> Response {
        // For whoever set the service up: a reason in our own words, with nothing of the message.
        // It is not counted against the address: a stranger must not be able to lock one out.
        eprintln!("sign-in: a message that ends sessions was refused: {wrong}");
        answered(StatusCode::BAD_REQUEST)
    };
    // The guard has found the `Host` to be a name of this server's own, so there is an origin.
    let Some(origin) = origin_of(&app, &headers) else {
        return refused(Wrong::Audience);
    };
    let client_id = outside.service.client_id(&origin.text).to_owned();
    let token = match &message {
        Ok(Form(message)) => message.logout_token.as_deref(),
        Err(_) => None,
    };
    let read = |token| outside.service.ending(token, &client_id, app.auth.now_ms());
    let ending = match token.ok_or(Wrong::NoMessage).and_then(read) {
        Ok(ending) => ending,
        Err(wrong) => return refused(wrong),
    };

    let doc = app.auth.accounts();
    let Some(account) = by_outside_id(&doc, &ending.id).filter(|a| usable(a, crate::auth::now())) else {
        return answered(StatusCode::OK);
    };
    let account_id = account.account_id.clone();
    let at = ending.at;
    let end = move |app: &App, account_id: &AccountId| {
        app.auth.sessions().ended_at_service(account_id, at);
        // Both hang on a `proof_key` that a password changed at the service does not change.
        app.device_codes.cancel(account_id);
        app.sign_ins.drop_approvals(account_id);
    };
    end(&app, &account_id);
    if !ending.devices {
        return answered(StatusCode::OK);
    }
    let until = ending.at.with_leeway();
    let (writer, shared) = (app.writer.clone(), app.clone());
    let written = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            if let Some(doc) = inst.devices_until(&account_id, until)? {
                shared.auth.replace(doc);
                // Once more: until a moment ago such a phone could still make a code or approve.
                end(&shared, &account_id);
            }
            Ok(())
        })
    })
    .await;
    match written {
        Ok(Ok(())) => answered(StatusCode::OK),
        // The sessions have ended; the phones have not, and the service may try again.
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()).into_response(),
    }
}

/// The cookie of the session the answer opens, or none when it confirms the one that asked.
fn taken(
    app: &App,
    outside: &Outside,
    asked: &Asked,
    token: Option<&str>,
    port: u16,
    now: u64,
) -> Result<Option<HeaderValue>, Wrong> {
    let expected = Expected {
        client_id: &asked.client_id,
        nonce: &asked.nonce,
        fresh: asked.again.is_some(),
    };
    let (id, made) = outside.service.check(token.ok_or(Wrong::NoToken)?, &expected, now)?;
    let doc = app.auth.accounts();
    let account = by_outside_id(&doc, &id)
        .filter(|a| usable(a, crate::auth::now()))
        .ok_or(Wrong::Nobody)?;
    if let Some(again) = &asked.again {
        let confirmed = again.account == account.account_id && app.auth.sessions().confirm(&again.session, account, now);
        return if confirmed { Ok(None) } else { Err(Wrong::SomebodyElse) };
    }
    // A message from the service that came between the question and this answer ends it: the person
    // signed in there before the event, and signs in once more.
    let token = (app.auth.sessions())
        .create_for_answer(account, now, made)
        .ok_or(Wrong::SinceEnded)?;
    // As a login does: a disabling, an end or a removal written since the document was read has
    // already ended the account's sessions, but not this one, made after: end it too.
    let current = app.auth.accounts();
    let still = current.accounts.iter().find(|a| a.account_id == account.account_id);
    if !still.is_some_and(|a| usable(a, crate::auth::now()) && proof_key(a) == proof_key(account)) {
        app.auth.sessions().end(&token);
        return Err(Wrong::Nobody);
    }
    Ok(Some(session_cookie(app, &token, asked.https, port)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIFE: u64 = 1_000;

    fn address(n: u8) -> IpAddr {
        IpAddr::from([10, 0, 0, n])
    }

    fn ask(questions: &Questions, from: u8, now_ms: u64) -> Sent {
        questions.ask(address(from), "https://photos.example", true, None, HOME, now_ms)
    }

    #[test]
    fn a_question_is_answered_once_by_the_browser_that_asked_it_and_before_it_ends() {
        let questions = Questions::new(LIFE);
        let sent = ask(&questions, 1, 0);
        assert!(questions.take(&sent.state, |_| Some(&sent.cookie), LIFE - 1).is_some());
        assert!(
            questions.take(&sent.state, |_| Some(&sent.cookie), LIFE - 1).is_none(),
            "used"
        );

        let late = ask(&questions, 1, 0);
        assert!(questions.take(&late.state, |_| Some(&late.cookie), LIFE).is_none(), "ended");

        let (mine, theirs) = (ask(&questions, 1, 0), ask(&questions, 2, 0));
        assert!(
            questions.take(&mine.state, |_| Some(&theirs.cookie), 1).is_none(),
            "another browser's"
        );
        assert!(
            questions.take(&mine.state, |_| Some(&mine.cookie), 1).is_none(),
            "known to others by now"
        );
        assert!(questions.take(&theirs.state, |_| None, 1).is_none(), "no cookie");
        assert!(questions.take("", |_| Some(""), 1).is_none());
    }

    #[test]
    fn over_https_only_the_cookie_no_other_site_can_set_is_looked_for() {
        let questions = Questions::new(LIFE);
        for https in [true, false] {
            let sent = questions.ask(address(1), "https://photos.example", https, None, HOME, 0);
            let mut looked_for = None;
            let taken = questions.take(
                &sent.state,
                |https| {
                    looked_for = Some(cookie_name(https, 8470));
                    Some(&sent.cookie)
                },
                1,
            );
            assert!(taken.is_some());
            let name = if https {
                "__Host-fotela_sign_in_8470"
            } else {
                "fotela_sign_in_8470"
            };
            assert_eq!(looked_for.as_deref(), Some(name));
        }
    }

    #[test]
    fn a_question_holds_nothing_it_was_sent_out_with_in_clear() {
        let questions = Questions::new(LIFE);
        let sent = ask(&questions, 1, 0);
        for one in [&sent.state, &sent.nonce, &sent.cookie] {
            assert_eq!(one.len(), 64);
        }
        assert!(sent.state != sent.nonce && sent.nonce != sent.cookie && sent.state != sent.cookie);
        let table = questions.lock();
        let (key, asked) = table.by_state.iter().next().unwrap();
        assert_eq!(
            [*key, asked.nonce, asked.cookie],
            [key_of(&sent.state), key_of(&sent.nonce), key_of(&sent.cookie)]
        );
    }

    #[test]
    fn an_address_that_asks_on_and_on_drops_its_own_oldest_question_and_nobody_elses() {
        let questions = Questions::new(LIFE);
        let other = ask(&questions, 2, 0);
        let mine: Vec<Sent> = (0..=PER_ADDRESS).map(|_| ask(&questions, 1, 0)).collect();
        let alive = |sent: &Sent| questions.lock().by_state.contains_key(&key_of(&sent.state));
        assert!(!alive(&mine[0]) && mine[1..].iter().all(alive) && alive(&other));
        for n in 0..IN_ALL {
            ask(&questions, u8::try_from(n / PER_ADDRESS).unwrap() + 10, 0);
        }
        assert_eq!(questions.lock().by_state.len(), IN_ALL);
        assert!(!alive(&other), "the oldest of all goes when the table is full");
    }

    #[test]
    fn every_screen_to_come_back_to_is_one_of_the_page() {
        for (name, path) in SCREENS {
            let path = path.split('?').next().unwrap();
            let section = path.strip_prefix("/settings/");
            assert!(section == Some(name) || path == format!("/{name}"), "{path}");
            let pages = crate::serve::PAGE_PATHS;
            assert!(section.is_some() || pages.contains(&path), "{path}");
        }
    }
}

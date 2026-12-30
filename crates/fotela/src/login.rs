//! Logging in and out, the first administrator, changing one's own password.
//!
//! Every password hash and every password check runs on a blocking thread,
//! never on the writer thread or an async worker, and only while holding one
//! of the two `hashing` permits: a hash takes tens of megabytes and tens of
//! milliseconds, and a flood of attempts must queue rather than exhaust the
//! machine. Guessing is slowed by the [`Throttle`], per address and login name.

use crate::auth::{Auth, Carried, Identity};
use crate::interim::Peer;
use crate::serve::{App, Failure, Message, code, fail_stop, only_keys};
use crate::throttle::{Limits, Throttle, Verdict};
use axum::Extension;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::header::{self, HeaderValue};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use fotela_core::accounts::{self, AccountChange, NewAccount, PasswordCost, Refusal, check_login, check_name, check_password};
use fotela_core::{Error, Tuning};
use fotela_protocol::accounts::Proof;
use fotela_protocol::{Account, AccountId, Role};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Passwords longer than this are never hashed: no account can have one.
const MAX_PASSWORD_BYTES: usize = 256;

/// What the dummy hash is made from; checked against when a login name is unknown.
const DUMMY_PASSWORD: &str = "fotela: no account has this login name";

/// The login routes' own state.
pub struct Login {
    pub(crate) throttle: Throttle,
    /// Two permits: at most two password hashes run at once. Owned permits are
    /// moved into the blocking task, so a client that goes away does not free
    /// one while its hash still runs.
    hashing: Arc<Semaphore>,
    /// `login_queue` permits: how many requests may wait for a `hashing` permit.
    waiting: Arc<Semaphore>,
    cost: PasswordCost,
    /// A hash of a fixed string, made once at start with `cost`, so that an
    /// unknown login name costs one verification like a known one.
    dummy: String,
    /// The cookie's `Max-Age`: the session idle time, in seconds.
    max_age_s: u64,
}

impl Login {
    pub fn new(tuning: &Tuning) -> fotela_core::Result<Self> {
        let cost = PasswordCost::from(tuning);
        Ok(Login {
            throttle: Throttle::new(Limits::from(tuning)),
            hashing: Arc::new(Semaphore::new(2)),
            waiting: Arc::new(Semaphore::new(tuning.login_queue)),
            cost,
            dummy: accounts::hash_password(DUMMY_PASSWORD, cost)?,
            max_age_s: tuning.session_idle_ms / 1000,
        })
    }
}

fn abandoned() -> Failure {
    Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())
}

/// The address the throttle counts a request under: the connection's peer, unless the peer is a
/// trusted proxy that says who it forwards for.
pub(crate) fn client_addr(app: &App, peer: SocketAddr, headers: &HeaderMap) -> IpAddr {
    let peer_ip = peer.ip().to_canonical();
    if !(app.reach().proxies.iter()).any(|p| p.to_canonical() == peer_ip) {
        return peer_ip;
    }
    // The last entry of the last header is the one the trusted proxy itself appended;
    // whatever came before it was supplied by the client.
    headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.rsplit(',').next())
        .and_then(|entry| entry.trim().parse::<IpAddr>().ok())
        .map_or(peer_ip, |forwarded| forwarded.to_canonical())
}

/// A hashing permit, waiting for one among at most `login_queue` others. `Err`: too many wait already.
async fn hashing_permit(app: &App) -> Result<OwnedSemaphorePermit, Failure> {
    // A free permit is taken at once, whatever the queue's size.
    if let Ok(permit) = app.login.hashing.clone().try_acquire_owned() {
        return Ok(permit);
    }
    let waiting = app.login.waiting.clone().try_acquire_owned().map_err(|_| {
        Failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "too many logins are waiting; try again in a moment".into(),
        )
    })?;
    let permit = app.login.hashing.clone().acquire_owned().await.map_err(|_| abandoned())?;
    drop(waiting);
    Ok(permit)
}

/// 503, with how long to wait: a second.
pub(crate) fn busy() -> Response {
    let mut response = Failure(
        StatusCode::SERVICE_UNAVAILABLE,
        "too many logins are waiting; try again in a moment".into(),
    )
    .into_response();
    response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(1u64));
    response
}

/// A failure as an answer; the 503 of a full queue says when to come back.
fn answer(failure: Failure) -> Response {
    let busy = failure.0 == StatusCode::SERVICE_UNAVAILABLE;
    let mut response = failure.into_response();
    if busy {
        response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(1u64));
    }
    response
}

/// Hash on a blocking thread, holding one of the two permits. Used by this brief and by brief 09.
pub(crate) async fn hash(app: &Arc<App>, password: String) -> Result<String, Failure> {
    let permit = hashing_permit(app).await?;
    let cost = app.login.cost;
    let hashed = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        accounts::hash_password(&password, cost)
    })
    .await;
    match hashed {
        Ok(Ok(phc)) => Ok(phc),
        Ok(Err(e)) => Err(Failure::from(e)),
        Err(_) => Err(abandoned()),
    }
}

/// The status a refusal is answered with.
pub(crate) fn refusal(r: &Refusal) -> Failure {
    let status = match r {
        Refusal::BadLogin
        | Refusal::BadName
        | Refusal::BadPassword
        | Refusal::NoSuchLibrary(_)
        | Refusal::BadDeviceName
        | Refusal::BadOutsideId
        | Refusal::BadNewOwner => StatusCode::BAD_REQUEST,
        Refusal::NoSuchAccount | Refusal::NoSuchDevice => StatusCode::NOT_FOUND,
        Refusal::LoginTaken
        | Refusal::LastAdministrator
        | Refusal::FirstMustBeAdministrator
        | Refusal::AccountsExist
        | Refusal::TooManyDevices
        | Refusal::Removed
        | Refusal::Outside
        | Refusal::OutsideIdTaken
        | Refusal::RemoveSelf
        | Refusal::NeedsNewOwner(_) => StatusCode::CONFLICT,
        Refusal::NotVerified => StatusCode::UNAUTHORIZED,
    };
    // Only where one status covers cases an app must tell apart; the rest take the status's own.
    let code = match r {
        Refusal::TooManyDevices => Some(code::TOO_MANY_DEVICES),
        Refusal::LoginTaken => Some(code::LOGIN_TAKEN),
        Refusal::Outside => Some(code::OUTSIDE_ACCOUNT),
        // The same answer as a wrong password (`wrong_login`), on purpose.
        Refusal::NotVerified => Some(code::WRONG_LOGIN),
        _ => None,
    };
    match code {
        Some(code) => Failure(status, Message::coded(code, r.to_string())),
        None => Failure(status, r.to_string().into()),
    }
}

/// An account as the page sees it: never its hash, nor its id at the sign-in service, only that it
/// has one.
pub(crate) fn shown(account: &Account) -> serde_json::Value {
    let role = match account.role {
        Role::Administrator => "administrator",
        Role::Member => "member",
    };
    let mut shown = serde_json::json!({
        "account_id": account.account_id.to_string(),
        "login": account.login,
        "name": account.name,
        "role": role,
    });
    if account.is_outside() {
        shown["outside"] = true.into();
    }
    shown
}

/// Read a JSON object with exactly the string fields `keys`, saying what is
/// wrong with it if anything is.
pub(crate) fn parse_strings<const N: usize>(body: &[u8], keys: [&str; N]) -> Result<[String; N], String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    only_keys(object, &keys)?;
    let mut values = Vec::with_capacity(N);
    for name in keys {
        match object.get(name) {
            Some(serde_json::Value::String(s)) => values.push(s.clone()),
            Some(_) => return Err(format!("\"{name}\" is not a string")),
            None => return Err(format!("\"{name}\" is missing")),
        }
    }
    Ok(values.try_into().expect("one value per key"))
}

pub(crate) fn bad_request(message: String) -> Response {
    Failure(StatusCode::BAD_REQUEST, message.into()).into_response()
}

/// 429, with how many seconds to wait, rounded up.
pub(crate) fn too_many(ms: u64) -> Response {
    let mut response = Failure(StatusCode::TOO_MANY_REQUESTS, "too many attempts; try again later".into()).into_response();
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(ms.div_ceil(1000)));
    response
}

/// The outcome of one throttled password check.
pub(crate) enum Attempt {
    Right(Box<Account>),
    Wrong,
    Wait {
        ms: u64,
    },
    /// Too many logins wait already; nothing was checked or counted.
    Busy,
}

/// Throttle and check `password`: for the account `id` names when there is
/// one, else for the account whose login name is `login` (ASCII case aside).
/// `login` is also the throttle's key. Exactly one verification is made when
/// the throttle lets the attempt through, against the dummy hash when there
/// is no such account or it has no password. A failure is counted here, on the blocking thread
/// right after the verification, so that a client that goes away while it
/// runs is counted as well; a success is not.
pub(crate) async fn attempt(
    app: &Arc<App>,
    addr: IpAddr,
    login: String,
    password: String,
    id: Option<AccountId>,
) -> Result<Attempt, Failure> {
    let throttle = &app.login.throttle;
    if let Verdict::Wait { ms } = throttle.check(addr, &login, app.auth.now_ms()) {
        return Ok(Attempt::Wait { ms });
    }
    if password.len() > MAX_PASSWORD_BYTES {
        throttle.failed(addr, &login, app.auth.now_ms());
        return Ok(Attempt::Wrong);
    }
    // Refused for want of room in the queue: not an attempt, nothing is counted.
    let permit = match hashing_permit(app).await {
        Ok(permit) => permit,
        Err(failure) if failure.0 == StatusCode::SERVICE_UNAVAILABLE => return Ok(Attempt::Busy),
        Err(failure) => return Err(failure),
    };
    // Attempts that queued behind the permit must not all get through.
    if let Verdict::Wait { ms } = throttle.check(addr, &login, app.auth.now_ms()) {
        return Ok(Attempt::Wait { ms });
    }
    let shared = app.clone();
    let key = login;
    let found = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let doc = shared.auth.accounts();
        let account = match &id {
            Some(id) => doc.accounts.iter().find(|a| &a.account_id == id),
            None => {
                let lower = key.to_ascii_lowercase();
                doc.accounts.iter().find(|a| a.login.to_ascii_lowercase() == lower)
            }
        };
        let set = account.and_then(|a| match a.proof() {
            Proof::Password(phc) => Some(phc),
            // Nobody has a password to it: the same work as for a login nobody has.
            Proof::Unset | Proof::Outside(_) | Proof::Nothing => None,
        });
        let right = accounts::verify_password(&password, set.unwrap_or(&shared.login.dummy)) && set.is_some();
        let found = account.filter(|a| right && accounts::usable(a, crate::auth::now())).cloned();
        if found.is_none() {
            shared.login.throttle.failed(addr, &key, shared.auth.now_ms());
        }
        found
    })
    .await
    .map_err(|_| abandoned())?;
    Ok(found.map_or(Attempt::Wrong, |account| Attempt::Right(Box::new(account))))
}

/// The account that can be asked again who it is: none while no account exists, and none under
/// `--no-login`, where there is no password.
pub(crate) fn asked_account<'a>(app: &App, identity: &'a Identity) -> Option<&'a Account> {
    match identity {
        Identity::Account(account) if !app.auth.no_login() => Some(account),
        _ => None,
    }
}

/// 400: the change needs the current password of the account that asks for it.
fn current_needed() -> Failure {
    Failure(
        StatusCode::BAD_REQUEST,
        Message::coded(code::CURRENT_NEEDED, "the current password is needed"),
    )
}

/// What a request of `account` that gives no password is refused with where it must say again who
/// asks: 400 `current_needed`.
///
/// A person who signs in with the sign-in service has no password: they sign in there again
/// (`/sign-in/start?again=1`), and for some minutes the session that asked then does instead
/// (`None`). Without that it is 403 `sign_in_again`.
pub(crate) fn unproved(app: &App, account: &Account, peer: &Peer, headers: &HeaderMap) -> Option<Failure> {
    if !account.is_outside() {
        return Some(current_needed());
    }
    if confirmed_for(app, headers, peer.local.port()).is_some() {
        return None;
    }
    let message = Message::coded(code::SIGN_IN_AGAIN, "sign in again with the sign-in service first");
    Some(Failure(StatusCode::FORBIDDEN, message))
}

/// `current`, the administrator's own password, on a change that gives power over the server
/// away: any account's password, an administrator, a reset link. The answer that refuses the
/// request, as [`check_again`] gives it. `None` when it is right, and when there is nobody to ask
/// ([`asked_account`]): then these routes ask for nothing.
pub(crate) async fn current_again(
    app: &Arc<App>,
    identity: &Identity,
    peer: &Peer,
    headers: &HeaderMap,
    current: Option<String>,
) -> Option<Response> {
    check_again(app, asked_account(app, identity)?, peer, headers, current).await
}

/// The password of the account a request is from, asked again in the same
/// request before a change that reaches outside the data directory or
/// destroys (OpenSpec `admin-console`, D2). The answer that refuses the request, or `None` when
/// the password is right: 403 saying `refused` when there is no account to ask
/// ([`asked_account`]), else as [`check_again`].
pub(crate) async fn password_again(
    app: &Arc<App>,
    identity: &Identity,
    peer: &Peer,
    headers: &HeaderMap,
    password: String,
    refused: &str,
) -> Option<Response> {
    match asked_account(app, identity) {
        Some(account) => check_again(app, account, peer, headers, Some(password)).await,
        None => Some(Failure(StatusCode::FORBIDDEN, refused.into()).into_response()),
    }
}

/// For a route that makes the server read files outside the data directory and asks for no
/// password: whoever reaches a server without accounts, or under `--no-login`, must not be able
/// to use it. `None` when there is an account ([`asked_account`]), else 403 saying `refused`.
pub(crate) fn needs_account(app: &App, identity: &Identity, refused: &str) -> Option<Response> {
    match asked_account(app, identity) {
        Some(_) => None,
        None => Some(Failure(StatusCode::FORBIDDEN, refused.into()).into_response()),
    }
}

/// `password` checked and throttled as a login of `account`; the answer that refuses it, if any:
/// [`unproved`] without one, 403 `wrong_current` for a wrong one, 429 or 503 as for a login. What it
/// says is not looked at for a person who has none.
async fn check_again(
    app: &Arc<App>,
    account: &Account,
    peer: &Peer,
    headers: &HeaderMap,
    password: Option<String>,
) -> Option<Response> {
    let Some(password) = password.filter(|_| !account.is_outside()) else {
        return unproved(app, account, peer, headers).map(IntoResponse::into_response);
    };
    let addr = client_addr(app, peer.addr, headers);
    let login = account.login.clone();
    match attempt(app, addr, login, password, Some(account.account_id.clone())).await {
        Ok(Attempt::Right(_)) => {
            app.login.throttle.succeeded(addr, &account.login);
            None
        }
        Ok(Attempt::Wrong) => {
            let message = Message::coded(code::WRONG_CURRENT, "the password is wrong");
            Some(Failure(StatusCode::FORBIDDEN, message).into_response())
        }
        Ok(Attempt::Wait { ms }) => Some(too_many(ms)),
        Ok(Attempt::Busy) => Some(busy()),
        Err(failure) => Some(failure.into_response()),
    }
}

/// A new session for `account`, answered as a successful login.
fn logged_in(app: &App, account: &Account, secure: bool, port: u16) -> Response {
    let token = app.auth.sessions().create(account, app.auth.now_ms());
    session_opened(app, account, &token, secure, port)
}

/// Whether the request came from an https page: its one `Origin` header starts with `https://`.
pub(crate) fn from_https(headers: &HeaderMap) -> bool {
    let mut origins = headers.get_all(header::ORIGIN).iter();
    match (origins.next(), origins.next()) {
        (Some(origin), None) => origin
            .to_str()
            .is_ok_and(|o| o.get(..8).is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))),
        _ => false,
    }
}

/// For how many milliseconds yet the session of a request that came to `port` counts as confirmed at
/// the sign-in service.
pub(crate) fn confirmed_for(app: &App, headers: &HeaderMap, port: u16) -> Option<u64> {
    let lasts_ms = app.outside.as_ref()?.confirm_ms;
    app.auth
        .sessions()
        .confirmed_for(Auth::token(headers, port)?, lasts_ms, app.auth.now_ms())
}

/// The cookie of the session `token`, opened at `port`.
pub(crate) fn session_cookie(app: &App, token: &str, secure: bool, port: u16) -> HeaderValue {
    let cookie = format!(
        "{}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}{}",
        crate::auth::cookie_name(port),
        app.login.max_age_s,
        if secure { "; Secure" } else { "" }
    );
    HeaderValue::from_str(&cookie).expect("a cookie is ASCII")
}

/// The answer to a successful login whose session is `token`, asked of `port`.
pub(crate) fn session_opened(app: &App, account: &Account, token: &str, secure: bool, port: u16) -> Response {
    (
        [
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (header::SET_COOKIE, session_cookie(app, token, secure, port)),
        ],
        Json(serde_json::json!({ "account": shown(account) })),
    )
        .into_response()
}

/// One answer for a wrong password, an unknown login and an account that cannot be used
/// (disabled, ended or removed).
pub(crate) fn wrong_login() -> Response {
    Failure(
        StatusCode::UNAUTHORIZED,
        Message::coded(code::WRONG_LOGIN, "wrong login name or password"),
    )
    .into_response()
}

pub(crate) fn no_content(extra: Option<HeaderValue>) -> Response {
    let mut response = (StatusCode::NO_CONTENT, [(header::CACHE_CONTROL, "no-store")]).into_response();
    if let Some(cookie) = extra {
        response.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    response
}

/// `POST /api/v1/session` `{"login", "password"}`: log in.
pub(crate) async fn log_in(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer { addr: peer, local, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let [login, password] = match parse_strings(&body, ["login", "password"]) {
        Ok(fields) => fields,
        Err(message) => return bad_request(message),
    };
    let addr = client_addr(&app, peer, &headers);
    match attempt(&app, addr, login.clone(), password, None).await {
        Ok(Attempt::Right(account)) => {
            let token = app.auth.sessions().create(&account, app.auth.now_ms());
            // The password was checked against the document of a moment ago. A
            // password change, a disabling, an end or a removal written since then
            // has already ended the account's sessions, but not this one, made
            // after: end it too.
            let doc = app.auth.accounts();
            let current = doc.accounts.iter().find(|a| a.account_id == account.account_id);
            let same = |a: &Account| accounts::proof_key(a) == accounts::proof_key(&account);
            if !current.is_some_and(|a| accounts::usable(a, crate::auth::now()) && same(a)) {
                app.auth.sessions().end(&token);
                return wrong_login();
            }
            app.login.throttle.succeeded(addr, &login);
            session_opened(&app, &account, &token, from_https(&headers), local.port())
        }
        // One answer for a wrong password, an unknown login and a disabled account.
        Ok(Attempt::Wrong) => wrong_login(),
        Ok(Attempt::Wait { ms }) => too_many(ms),
        Ok(Attempt::Busy) => busy(),
        Err(failure) => answer(failure),
    }
}

/// `DELETE /api/v1/session`: end the session the cookie names and clear the cookie.
pub(crate) async fn log_out(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer { local, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
) -> Response {
    if let Some(token) = Auth::token(&headers, local.port()) {
        app.auth.sessions().end(token);
    }
    let cookie = format!(
        "{}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0{}",
        crate::auth::cookie_name(local.port()),
        if from_https(&headers) { "; Secure" } else { "" }
    );
    no_content(Some(HeaderValue::from_str(&cookie).expect("a cookie is ASCII")))
}

/// `POST /api/setup` `{"login", "name", "password"}`: the first administrator, while no account exists.
pub(crate) async fn setup(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer { local, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !app.auth.accounts().accounts.is_empty() {
        return refusal(&Refusal::AccountsExist).into_response();
    }
    let [login, name, password] = match parse_strings(&body, ["login", "name", "password"]) {
        Ok(fields) => fields,
        Err(message) => return bad_request(message),
    };
    let checked = check_login(&login).and_then(|login| {
        check_name(&name)?;
        check_password(&password)?;
        Ok(login)
    });
    let login = match checked {
        Ok(login) => login,
        Err(r) => return refusal(&r).into_response(),
    };
    let password_hash = match hash(&app, password).await {
        Ok(phc) => phc,
        Err(failure) => return answer(failure),
    };
    let new = NewAccount {
        login,
        name,
        role: Role::Administrator,
        password_hash,
    };
    let writer = app.writer.clone();
    let shared = app.clone();
    // The document the guard reads is replaced on the writer thread, right
    // after it was written: in the order the changes were written, and even
    // when the client goes away while this handler waits.
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            Ok(inst.account_setup(new)?.map(|(doc, id)| {
                let account = doc.accounts.iter().find(|a| a.account_id == id).cloned();
                shared.auth.replace(doc);
                account
            }))
        })
    })
    .await;
    match result {
        Ok(Ok(Ok(Some(account)))) => logged_in(&app, &account, from_https(&headers), local.port()),
        Ok(Ok(Ok(None))) => abandoned().into_response(),
        Ok(Ok(Err(r))) => refusal(&r).into_response(),
        Ok(Err(Error::Rejected(message))) => bad_request(message),
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned().into_response(),
    }
}

/// `"new"` and, optionally, `"current"`.
fn parse_new_password(body: &[u8]) -> Result<(Option<String>, String), String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    only_keys(object, &["current", "new"])?;
    let text = |name: &str| match object.get(name) {
        Some(serde_json::Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("\"{name}\" is not a string")),
        None => Ok(None),
    };
    let new = text("new")?.ok_or("\"new\" is missing")?;
    Ok((text("current")?, new))
}

/// `POST /api/v1/account/password` `{"current"?, "new"}`: change one's own
/// password; every other session of the account ends. `current` may be left out
/// only by the token of a device that logged in with the password. A device
/// stays signed in while every other device ends.
pub(crate) async fn change_password(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(Peer { addr: peer, local, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (current, new) = match parse_new_password(&body) {
        Ok(fields) => fields,
        Err(message) => return bad_request(message),
    };
    let Identity::Account(account) = identity else {
        return bad_request("log in to change a password".into());
    };
    // Before the current password is looked at: there is none it could be, from a browser or a phone.
    if account.is_outside() {
        return refusal(&Refusal::Outside).into_response();
    }
    let id = account.account_id.clone();
    // The device the request came with, when it came with a device token of this account.
    let device = match app.auth.carried(&headers) {
        Carried::Token(token) => {
            let hashed = accounts::device_token_hash(token);
            app.auth
                .accounts()
                .devices
                .iter()
                .find(|d| d.token == hashed && d.account_id == id)
                .cloned()
        }
        _ => None,
    };
    match current {
        Some(current) => {
            let addr = client_addr(&app, peer, &headers);
            match attempt(&app, addr, account.login.clone(), current, Some(id.clone())).await {
                // The current password proves who asks, as a login does: the failures counted
                // for this address and login name are forgotten.
                Ok(Attempt::Right(_)) => app.login.throttle.succeeded(addr, &account.login),
                Ok(Attempt::Wrong) => {
                    let message = Message::coded(code::WRONG_CURRENT, "the current password is wrong");
                    return Failure(StatusCode::FORBIDDEN, message).into_response();
                }
                Ok(Attempt::Wait { ms }) => return too_many(ms),
                Ok(Attempt::Busy) => return busy(),
                Err(failure) => return answer(failure),
            }
        }
        // A phone that logged in with the password may set it without the old one. A browser may
        // not, nor a phone added from one: a minute at someone's open browser would be enough
        // to add a phone and take the account with it.
        None if device.as_ref().is_some_and(|d| d.by.is_none()) => {}
        None => return current_needed().into_response(),
    }
    if let Err(r) = check_password(&new) {
        return refusal(&r).into_response();
    }
    let password_hash = match hash(&app, new).await {
        Ok(phc) => phc,
        Err(failure) => return answer(failure),
    };
    let from_device = device.is_some();
    let change = AccountChange {
        password_hash: Some(password_hash),
        keep_device: device.map(|d| d.device_id),
        ..Default::default()
    };
    let writer = app.writer.clone();
    let shared = app.clone();
    // A phone's own request ends every session of the account; a browser keeps its own.
    let keep = if from_device {
        None
    } else {
        Auth::token(&headers, local.port()).map(str::to_owned)
    };
    // As in `setup`: the new document and the end of the other sessions take
    // effect on the writer thread, in order, whether or not the client waits.
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            Ok(inst.account_change(&id, change)?.map(|doc| {
                // The session kept takes the new password's fingerprint, or the next start
                // would end it.
                let changed = doc.accounts.iter().find(|a| a.account_id == id).cloned();
                shared.auth.replace(doc);
                match changed {
                    Some(account) => shared.auth.sessions().password_changed(&account, keep.as_deref()),
                    None => shared.auth.sessions().end_account(&id, None),
                }
            }))
        })
    })
    .await;
    match result {
        Ok(Ok(Ok(()))) => no_content(None),
        Ok(Ok(Err(r))) => refusal(&r).into_response(),
        Ok(Err(Error::Rejected(message))) => bad_request(message),
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned().into_response(),
    }
}

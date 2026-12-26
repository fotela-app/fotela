//! Who a request is from and what it may do: the one guard's decision.
//!
//! Every route of the server says what it needs ([`Needs`]); the guard in
//! `serve.rs` finds out who asks ([`Auth::identify`]) and which library the
//! request names, and [`decide`] answers. While no account exists everyone is
//! [`Identity::Open`] and everything is allowed, as before accounts.
//!
//! There are two ways in, never mixed: the session cookie of the server's own
//! page, and a device token in `Authorization: Bearer` ([`Auth::carried`],
//! [`Auth::device`]). A token is never [`Identity::Open`].

use crate::serve::Libraries;
use crate::session::Sessions;
use axum::http::HeaderMap;
use axum::http::header;
use fotela_core::accounts::{device_token_hash, usable};
use fotela_core::sharing::{effective_grants, groups_of};
use fotela_protocol::{Account, AccountId, AccountsDoc, DeviceId, Level, LibraryDoc, LibraryId, Role, Timestamp};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// What every device token starts with.
const TOKEN_PREFIX: &str = "fd1_";
/// `fd1_` and 64 lower-case hexadecimal characters.
const TOKEN_LEN: usize = 68;

/// The time an account's end is compared with: the system clock, to the second.
pub(crate) fn now() -> Timestamp {
    Timestamp::from_unix_seconds(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX)),
    )
}

/// Unix time in milliseconds, from the system clock: what a session's last use is kept in.
pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Where a request names its library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Where {
    /// The `slug` path parameter.
    Slug,
    /// The library of the `asset_id` path parameter.
    Asset,
    /// The library of the upload in the `id` path parameter.
    Upload,
    /// The library of the album in the `album_id` path parameter.
    Album,
}

/// What a route takes as its request body, when the request changes something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body {
    /// `application/json`; any other `Content-Type` is refused with 415.
    Json,
    /// A file's bytes, any `Content-Type`.
    File,
    /// `application/x-www-form-urlencoded`, as a page's form is sent; any other is refused with 415.
    Form,
    /// Nothing is read.
    Empty,
}

impl Body {
    pub fn name(self) -> &'static str {
        match self {
            Body::Json => "json",
            Body::File => "file",
            Body::Form => "form",
            Body::Empty => "empty",
        }
    }
}

/// Who created the upload a request names; `None` inside: it was created
/// without an account (no accounts existed, or `serve --no-login` without a session).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadOwner(pub Option<String>);

/// What a route needs from whoever asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    Nothing,
    Session,
    Reader(Where),
    /// What `Reader` admits, and also a member with no grant on the library when the album or
    /// asset the request names is shown to it: in an album whose sharing is on and that names
    /// it (`album.share`, `album.grant`), the asset not in the trash.
    Shown(Where),
    Writer(Where),
    /// An administrator, or a member whose level on the library is `owner` (its own grant or a
    /// group's): who may share a library.
    Owner(Where),
    Administrator,
    /// A guest of a live collect link (the `fotela_guest` cookie), and no one else: what is
    /// under `/c/`. On every other route a guest is no one.
    CollectLink,
    /// As `CollectLink`, on an upload (the `id` path parameter) that guest created.
    CollectUpload,
}

impl Needs {
    pub fn name(self) -> &'static str {
        match self {
            Needs::Nothing => "nothing",
            Needs::Session => "session",
            Needs::Reader(_) => "reader",
            Needs::Shown(_) => "reader or shown",
            Needs::Writer(_) => "writer",
            Needs::Owner(_) => "owner",
            Needs::Administrator => "administrator",
            Needs::CollectLink => "guest",
            Needs::CollectUpload => "guest's upload",
        }
    }
}

/// Who may send a change to a route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    /// The server's own page, or a device with a token.
    Page,
    /// As `Page`, and also a request with no `Origin` header at all and no token: how a device logs in.
    PageOrDevice,
    /// As `Page`, and only from the computer the server runs on, through no proxy
    /// ([`on_this_computer`]): how a folder dialog is opened on that computer's screen.
    ThisComputer,
    /// Any page at all: how the sign-in service of `[sign_in]` sends its answer, a form its page has the
    /// browser send. For that one route alone, which judges what the form holds and does nothing
    /// without a question this browser asked (`outside.rs`).
    SignInService,
    /// No page at all: how that service's own server says that a person's sessions end. For that
    /// one route alone, which does nothing without a message the service signed; a request with an
    /// `Origin` is refused, since no page has any business with it (`outside.rs`).
    SignInMessage,
}

impl From {
    pub fn name(self) -> &'static str {
        match self {
            From::Page => "page",
            From::PageOrDevice => "page or device",
            From::ThisComputer => "this computer",
            From::SignInService => "sign-in service",
            From::SignInMessage => "sign-in service's message",
        }
    }
}

/// Whether a request is from the computer the server runs on: it came from a loopback address,
/// the page it is from (or the name it was sent to) is a loopback host, and it went through no
/// proxy.
/// A proxy on the same computer connects from a loopback address too, so a request that names
/// one (`Forwarded`, `X-Forwarded-For`, `X-Forwarded-Host`, `X-Real-IP`) is not from here,
/// whatever `trust_proxy` says. The page is the `Origin`, which the browser sets: a page reached
/// through a name of the network has that name there, even when the connection is loopback. A
/// browser sends no `Origin` with a `GET` of its own server, nor does a program with a token;
/// then the `Host` stands for it. A change from a page always has its `Origin` (the guard wants it).
pub fn on_this_computer(peer: std::net::IpAddr, headers: &HeaderMap) -> bool {
    const PROXIES: [&str; 4] = ["forwarded", "x-forwarded-for", "x-forwarded-host", "x-real-ip"];
    if !peer.to_canonical().is_loopback() || PROXIES.iter().any(|name| headers.contains_key(*name)) {
        return false;
    }
    let one = |name| {
        let mut values = headers.get_all(name).iter();
        match (values.next(), values.next()) {
            (Some(value), None) => Some(value.to_str().ok()),
            (None, _) => None,
            (Some(_), Some(_)) => Some(None),
        }
    };
    let authority = match one(header::ORIGIN) {
        Some(origin) => origin.and_then(|o| o.strip_prefix("http://").or_else(|| o.strip_prefix("https://"))),
        None => one(header::HOST).flatten(),
    };
    let host = authority.and_then(|rest| match rest.strip_prefix('[') {
        Some(v6) => v6.split_once(']').map(|(inside, _)| inside),
        None => rest.split(':').next(),
    });
    match host {
        Some(host) if host.eq_ignore_ascii_case("localhost") => true,
        Some(host) => host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.to_canonical().is_loopback()),
        None => false,
    }
}

/// One entry of the route table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Route {
    /// "GET", "POST", "DELETE"; a HEAD request counts as GET.
    pub method: &'static str,
    /// The path pattern, in axum's syntax.
    pub path: &'static str,
    pub needs: Needs,
    pub from: From,
    pub body: Body,
    /// The setting it changes that whoever runs the server can fix; it is then refused to everybody.
    pub fixed_by: Option<fotela_core::Fixable>,
    /// It goes on while the server is look only. A `GET` does without this; anything else is refused.
    pub goes_on: bool,
}

/// What a request carries besides a cookie.
#[derive(Debug, PartialEq, Eq)]
pub enum Carried<'a> {
    /// No `Authorization` header of the `Bearer` scheme.
    NoToken,
    /// Exactly one, and what follows the scheme, trimmed of spaces and tabs (perhaps nothing).
    Token(&'a str),
    /// Two or more: which one counts would depend on who reads them.
    Several,
}

/// Who a request is from.
#[derive(Debug, Clone)]
pub enum Identity {
    /// No account exists, or the server runs with --no-login and the request has no session:
    /// everything is allowed, as before accounts.
    Open,
    Account(Arc<Account>),
}

impl Identity {
    pub fn is_administrator(&self) -> bool {
        match self {
            Identity::Open => true,
            Identity::Account(account) => account.role == Role::Administrator,
        }
    }

    /// Open and administrators have every library as owners; a member has its grant. The guard's
    /// identities carry the account's effective grants (its own and its groups', design P10);
    /// one built from the document's account alone counts its own grants only.
    pub fn level(&self, library: &LibraryId) -> Option<Level> {
        match self {
            Identity::Account(account) if account.role == Role::Member => account
                .grants
                .iter()
                .filter(|g| &g.library_id == library)
                .map(|g| g.level)
                .max(),
            _ => Some(Level::Owner),
        }
    }

    /// The actor journal records of this identity's changes name.
    pub fn actor(&self) -> String {
        match self {
            Identity::Open => "web".into(),
            Identity::Account(account) => format!("user:{}", account.account_id),
        }
    }
}

/// The identity the guard hands on for an account: with its effective grants, its own and its
/// groups' on libraries it has not left, so that every decision counts groups.
pub(crate) fn as_guarded(doc: &AccountsDoc, account: &Account) -> Identity {
    let mut account = account.clone();
    account.grants = effective_grants(doc, &account);
    Identity::Account(Arc::new(account))
}

/// The guest cookie's name; its path is `/c`.
pub const GUEST_COOKIE: &str = "fotela_guest";

/// A guest of a collect link: not an account, and nothing kept about it on the server. Made only
/// from the [`GUEST_COOKIE`] of a request to a guest route, while its link is live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guest {
    pub link_id: String,
    /// The first 32 hexadecimal characters of the BLAKE3 hash of the guest's secret.
    pub guest_id: String,
    pub album_id: String,
    pub library_id: LibraryId,
    pub guests_see: bool,
}

impl Guest {
    /// The owner an upload of this guest carries: only the same guest of the same link reaches it.
    pub fn owner(&self) -> String {
        format!("link:{}:{}", self.link_id, self.guest_id)
    }
}

/// The guest id of a secret.
pub fn guest_id_of(secret: &str) -> String {
    blake3::hash(secret.as_bytes()).to_hex()[..32].to_owned()
}

/// A new guest secret: 64 lower-case hexadecimal characters from the system's random source.
pub fn new_guest_secret() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(std::io::Error::other)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The cookie's value: `<link_id>.<secret>`.
pub fn guest_cookie_value(link_id: &str, secret: &str) -> String {
    format!("{link_id}.{secret}")
}

/// The link and secret of the one [`GUEST_COOKIE`] a request carries, checked for form only.
/// None, two of them, or one of another form: no guest.
pub fn guest_cookie(headers: &HeaderMap) -> Option<(String, String)> {
    let mut found = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .filter(|(name, _)| *name == GUEST_COOKIE)
        .map(|(_, value)| value);
    let (Some(value), None) = (found.next(), found.next()) else {
        return None;
    };
    let (link, secret) = value.split_once('.')?;
    let hex = |s: &str| s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    (fotela_protocol::LinkId::parse(link).is_ok() && secret.len() == 64 && hex(secret))
        .then(|| (link.to_owned(), secret.to_owned()))
}

/// What the guard knows of a guest route's caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuestCheck {
    /// No guest cookie, or not a guest route.
    NoGuest,
    /// The cookie's link is not one the index has live, or is another library's.
    Dead,
    Off,
    Ended,
    Guest(Guest),
}

/// The guest a cookie makes, judged by its link as the index has it now (`row`) at `now`.
pub fn guest_check(cookie: Option<(String, String)>, row: Option<&fotela_core::CollectRow>, now: Timestamp) -> GuestCheck {
    let Some((link_id, secret)) = cookie else {
        return GuestCheck::NoGuest;
    };
    let Some(row) = row.filter(|r| r.link_id == link_id && !r.removed) else {
        return GuestCheck::Dead;
    };
    if !row.on {
        return GuestCheck::Off;
    }
    // A time that cannot be read is an end that has passed.
    if let Some(ends) = &row.ends
        && Timestamp::parse(ends).is_none_or(|ends| ends <= now)
    {
        return GuestCheck::Ended;
    }
    GuestCheck::Guest(Guest {
        guest_id: guest_id_of(&secret),
        link_id,
        album_id: row.album_id.clone(),
        library_id: row.library_id.clone(),
        guests_see: row.guests_see,
    })
}

/// The guard's answer: go on, 401, 404 or 403.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Go on, admitted only because what the request names is shown to the account (a `Shown`
    /// route, no grant on the library).
    AllowShown,
    Unauthorized,
    NotFound,
    Forbidden,
    /// 403 for a guest whose link is switched off.
    LinkOff,
    /// 403 for a guest whose link has ended.
    LinkEnded,
}

/// How a request that names a library was let in, put in its extensions beside the identity. A
/// handler may shape its answer by it (an asset's detail through an album shows that album only);
/// it never decides by it who may ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// A grant on the library, an administrator, or no accounts at all.
    Library,
    /// Only an album of the library shown to the account.
    Shown,
}

/// May `identity` (`None`: no one is logged in) do what a route that `needs`
/// this does? `library`: the library the request names, when it names one
/// that exists. A member is told "not found" for a library it has no grant
/// on, so that it cannot learn which libraries exist.
///
/// `upload`: who created the upload a `Upload` route names, when it exists.
/// Only its creator may touch it; everyone else, administrators too, is told
/// "not found".
///
/// `shown`: whether the album or asset a `Shown` route names is shown to the
/// account (the guard asks only for a member without a level on the library).
/// It admits nothing on any other route.
pub fn decide(
    needs: Needs,
    identity: Option<&Identity>,
    library: Option<&LibraryId>,
    upload: Option<&UploadOwner>,
    shown: bool,
) -> Decision {
    if needs == Needs::Nothing {
        return Decision::Allow;
    }
    let Some(identity) = identity else {
        return Decision::Unauthorized;
    };
    if let Needs::Reader(Where::Upload) | Needs::Writer(Where::Upload) = needs {
        let theirs = match (upload, identity) {
            (Some(UploadOwner(None)), Identity::Open) => true,
            (Some(UploadOwner(Some(owner))), Identity::Account(a)) => *owner == a.account_id.to_string(),
            _ => false,
        };
        if !theirs {
            return Decision::NotFound;
        }
    }
    let wanted = match needs {
        Needs::Nothing | Needs::Session => return Decision::Allow,
        Needs::Administrator if identity.is_administrator() => return Decision::Allow,
        Needs::Administrator => return Decision::Forbidden,
        Needs::Reader(_) | Needs::Shown(_) => Level::Reader,
        Needs::Writer(_) => Level::Writer,
        Needs::Owner(_) => Level::Owner,
        // Only a guest is let in, and [`decide_all`] knows guests.
        Needs::CollectLink | Needs::CollectUpload => return Decision::Unauthorized,
    };
    // The handler answers for a library or asset that does not exist as it always has.
    if identity.is_administrator() {
        return Decision::Allow;
    }
    match library.and_then(|l| identity.level(l)) {
        None if matches!(needs, Needs::Shown(_)) && shown && library.is_some() && matches!(identity, Identity::Account(_)) => {
            Decision::AllowShown
        }
        None => Decision::NotFound,
        Some(level) if level < wanted => Decision::Forbidden,
        Some(_) => Decision::Allow,
    }
}

/// [`decide`], with what the guard knows of guests and of a guest's file that waits.
///
/// On `CollectLink` and `CollectUpload` only `guest` counts (`identity` is no one: a session or
/// a device token is not looked at); on every other route a guest is no one. `waiting`: the
/// asset an asset route names is a guest's file that no writer has let in; only a writer of its
/// library reaches it, so that writers see it in the waiting list.
pub fn decide_all(
    needs: Needs,
    identity: Option<&Identity>,
    guest: &GuestCheck,
    library: Option<&LibraryId>,
    upload: Option<&UploadOwner>,
    shown: bool,
    waiting: bool,
) -> Decision {
    if let Needs::CollectLink | Needs::CollectUpload = needs {
        let guest = match guest {
            GuestCheck::NoGuest => return Decision::Unauthorized,
            GuestCheck::Dead => return Decision::NotFound,
            GuestCheck::Off => return Decision::LinkOff,
            GuestCheck::Ended => return Decision::LinkEnded,
            GuestCheck::Guest(guest) => guest,
        };
        if needs == Needs::CollectUpload && upload != Some(&UploadOwner(Some(guest.owner()))) {
            return Decision::NotFound;
        }
        return Decision::Allow;
    }
    let decision = decide(needs, identity, library, upload, shown);
    if !waiting || !matches!(decision, Decision::Allow | Decision::AllowShown) {
        return decision;
    }
    match identity {
        Some(who) if who.is_administrator() => decision,
        Some(who) if decision == Decision::Allow && library.and_then(|l| who.level(l)) >= Some(Level::Writer) => decision,
        _ => Decision::NotFound,
    }
}

/// What the guard knows: the accounts, who is logged in, the libraries.
pub struct Auth {
    accounts: RwLock<Arc<AccountsDoc>>,
    sessions: Arc<Sessions>,
    no_login: bool,
    /// The server's one list, shared with the rest of it: a library created while it runs is here.
    libraries: Libraries,
    /// Unix seconds of each device's last use since the server started; in memory only.
    last_used: Mutex<HashMap<DeviceId, i64>>,
}

/// The session cookie's name for a request that came to `port`. It follows
/// the port, so that two servers on one machine do not share sessions: a
/// session survives a change of the listening setting but not of the port.
/// While a change waits to be kept the server listens on two ports, and each
/// takes its own cookie.
pub fn cookie_name(port: u16) -> String {
    format!("fotela_session_{port}")
}

impl Auth {
    #[cfg(test)]
    pub(crate) fn new(accounts: AccountsDoc, libraries: Libraries, no_login: bool, session_idle_ms: u64) -> Self {
        Auth::with_sessions(accounts, libraries, no_login, Arc::new(Sessions::new(session_idle_ms)))
    }

    /// With the sessions `serve` loaded from the kept file.
    pub(crate) fn with_sessions(accounts: AccountsDoc, libraries: Libraries, no_login: bool, sessions: Arc<Sessions>) -> Self {
        Auth {
            accounts: RwLock::new(Arc::new(accounts)),
            sessions,
            no_login,
            libraries,
            last_used: Mutex::new(HashMap::new()),
        }
    }

    /// Unix time in milliseconds ([`now_ms`]). Users only compare two of its values.
    pub fn now_ms(&self) -> u64 {
        now_ms()
    }

    pub fn accounts(&self) -> Arc<AccountsDoc> {
        // A holder that panicked leaves a whole document: it is replaced in one assignment.
        self.accounts.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// After a change was written.
    pub fn replace(&self, doc: AccountsDoc) {
        *self.accounts.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = Arc::new(doc);
    }

    pub fn sessions(&self) -> &Sessions {
        &self.sessions
    }

    pub fn no_login(&self) -> bool {
        self.no_login
    }

    /// The libraries as they are now.
    pub fn libraries(&self) -> Arc<Vec<LibraryDoc>> {
        self.libraries.now()
    }

    pub fn library(&self, slug: &str) -> Option<LibraryDoc> {
        self.libraries.find(slug)
    }

    /// The session token a request that came to `port` carries: the value
    /// of the cookie named [`cookie_name`] for it.
    pub fn token(headers: &HeaderMap, port: u16) -> Option<&str> {
        let name = cookie_name(port);
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(found, _)| *found == name)
            .map(|(_, value)| value)
    }

    /// The device token a request carries. A header that is not text, or of
    /// another scheme (a reverse proxy's own `Basic` password), is no token.
    /// `Bearer` with nothing after it is an empty token, not none: the HTTP
    /// parser drops the trailing spaces of `Bearer `, and such a request must
    /// not fall back to [`Identity::Open`].
    pub fn carried<'a>(&self, headers: &'a HeaderMap) -> Carried<'a> {
        let mut tokens = headers
            .get_all(header::AUTHORIZATION)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .filter_map(|value| {
                let scheme = value.get(..6)?;
                let rest = &value[6..];
                let blank = [' ', '\t'];
                (scheme.eq_ignore_ascii_case("Bearer") && (rest.is_empty() || rest.starts_with(blank)))
                    .then(|| rest.trim_matches(blank))
            });
        match (tokens.next(), tokens.next()) {
            (None, _) => Carried::NoToken,
            (Some(token), None) => Carried::Token(token),
            (Some(_), Some(_)) => Carried::Several,
        }
    }

    /// The account a device token is for, and note that the device was used now.
    /// Something that does not look like a token is not looked up.
    pub fn device(&self, token: &str) -> Option<Identity> {
        if token.len() != TOKEN_LEN || !token.starts_with(TOKEN_PREFIX) {
            return None;
        }
        let doc = self.accounts();
        let hash = device_token_hash(token);
        let device = doc.devices.iter().find(|d| d.token == hash)?;
        let now = now();
        let account = doc
            .accounts
            .iter()
            .find(|a| a.account_id == device.account_id && usable(a, now))?;
        self.last_used
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(device.device_id.clone(), now.unix_seconds());
        Some(as_guarded(&doc, account))
    }

    /// The groups that hold the account, by id: what an album shared with a group is asked with.
    pub fn groups_of(&self, account: &AccountId) -> Vec<String> {
        groups_of(&self.accounts(), account)
            .into_iter()
            .map(|g| g.to_string())
            .collect()
    }

    /// When a device was last used since the server started.
    pub fn last_used(&self, device: &DeviceId) -> Option<Timestamp> {
        self.last_used
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(device)
            .map(|&seconds| Timestamp::from_unix_seconds(seconds))
    }

    /// `None`: the request must log in first. A device token is its device's
    /// account or no one, never [`Identity::Open`]. `port`: the one the
    /// request came to.
    pub fn identify(&self, headers: &HeaderMap, port: u16) -> Option<Identity> {
        match self.carried(headers) {
            Carried::Token(token) => return self.device(token),
            Carried::Several => return None,
            Carried::NoToken => {}
        }
        let doc = self.accounts();
        if let Some(token) = Auth::token(headers, port)
            && let Some(id) = self.sessions().find(token, self.now_ms())
            && let Some(account) = doc.accounts.iter().find(|a| a.account_id == id && usable(a, now()))
        {
            return Some(as_guarded(&doc, account));
        }
        if doc.accounts.is_empty() || self.no_login() {
            Some(Identity::Open)
        } else {
            None
        }
    }

    /// Whether a request the guard let in as `account` still is that account's. The guard judges the
    /// head; whoever sends the body an hour later was let in an hour ago. A handler that gives out a
    /// new way in asks this once the body is there, after it has read
    /// [`Sessions::ended_at`](crate::session::Sessions::ended_at): in that order no message of the
    /// sign-in service falls in between.
    pub(crate) fn still(&self, headers: &HeaderMap, port: u16, account: &AccountId) -> bool {
        matches!(self.identify(headers, port), Some(Identity::Account(now)) if &now.account_id == account)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use fotela_protocol::{AccountId, Device, Grant, Slug};
    use std::collections::BTreeMap;

    const PORT: u16 = 8470;
    const IDLE: u64 = 60_000;

    fn library_id(n: u128) -> LibraryId {
        LibraryId::from_u128(n)
    }

    fn library(n: u128, slug: &str) -> LibraryDoc {
        LibraryDoc {
            v: 1,
            library_id: library_id(n),
            slug: Slug::parse(slug).unwrap(),
            name: slug.into(),
            created_at: Timestamp::from_unix_seconds(0),
            external_root: None,
        }
    }

    fn account(n: u128, role: Role, grants: &[(u128, Level)]) -> Account {
        Account {
            account_id: AccountId::from_u128(n),
            login: format!("person{n}"),
            name: format!("Person {n}"),
            role,
            password: "$argon2id$v=19$m=64,t=1,p=1$c2FsdHNhbHQ$aGFzaGhhc2g".into(),
            disabled: false,
            created: Timestamp::from_unix_seconds(0),
            grants: grants
                .iter()
                .map(|&(library, level)| Grant {
                    library_id: library_id(library),
                    level,
                    since: None,
                    extra: BTreeMap::new(),
                })
                .collect(),
            ends: None,
            invitation: None,
            left: Vec::new(),
            outside_id: None,
            removed: false,
            seen_shared: None,
            extra: BTreeMap::new(),
        }
    }

    fn doc(accounts: Vec<Account>) -> AccountsDoc {
        AccountsDoc {
            accounts,
            ..AccountsDoc::empty()
        }
    }

    fn auth(accounts: Vec<Account>, no_login: bool) -> Auth {
        Auth::new(
            doc(accounts),
            Libraries::new(vec![library(1, "family"), library(2, "trips")]),
            no_login,
            IDLE,
        )
    }

    fn cookies(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(header::COOKIE, HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    fn session(auth: &Auth, n: u128) -> HeaderMap {
        let doc = auth.accounts();
        let found = doc.accounts.iter().find(|a| a.account_id == AccountId::from_u128(n));
        let who = found.cloned().unwrap_or_else(|| account(n, Role::Member, &[]));
        let token = auth.sessions().create(&who, auth.now_ms());
        cookies(&[&format!("{}={token}", cookie_name(PORT))])
    }

    fn of(identity: Option<Identity>) -> Option<AccountId> {
        match identity {
            Some(Identity::Account(a)) => Some(a.account_id.clone()),
            _ => None,
        }
    }

    /// Who may ask, by name, for the decision matrix.
    fn identities() -> Vec<(&'static str, Option<Identity>)> {
        let member = |grants: &[(u128, Level)]| Some(Identity::Account(Arc::new(account(2, Role::Member, grants))));
        vec![
            ("no one", None),
            ("open", Some(Identity::Open)),
            (
                "administrator",
                Some(Identity::Account(Arc::new(account(1, Role::Administrator, &[])))),
            ),
            ("member without a grant", member(&[(2, Level::Owner)])),
            ("reader", member(&[(1, Level::Reader)])),
            ("writer", member(&[(1, Level::Writer)])),
            ("owner", member(&[(1, Level::Owner)])),
        ]
    }

    /// What `decide` must answer, written out case by case.
    fn expected(needs: Needs, who: &str, library_named: bool, shown: bool) -> Decision {
        use Decision::*;
        let level = match who {
            "reader" => Some(Level::Reader),
            "writer" => Some(Level::Writer),
            "owner" => Some(Level::Owner),
            _ => None,
        };
        match (needs, who) {
            (Needs::Nothing, _) => Allow,
            (_, "no one") => Unauthorized,
            // Only a guest, which `decide` does not know.
            (Needs::CollectLink | Needs::CollectUpload, _) => Unauthorized,
            (Needs::Session, _) => Allow,
            (Needs::Administrator, "open" | "administrator") => Allow,
            (Needs::Administrator, _) => Forbidden,
            (_, "open" | "administrator") => Allow,
            (Needs::Reader(_) | Needs::Shown(_) | Needs::Writer(_) | Needs::Owner(_), _) if !library_named => NotFound,
            (Needs::Reader(_), _) => level.map_or(NotFound, |_| Allow),
            (Needs::Shown(_), _) => match level {
                Some(_) => Allow,
                None if shown => AllowShown,
                None => NotFound,
            },
            (Needs::Writer(_), _) => match level {
                None => NotFound,
                Some(Level::Reader) => Forbidden,
                Some(_) => Allow,
            },
            (Needs::Owner(_), _) => match level {
                None => NotFound,
                Some(Level::Owner) => Allow,
                Some(_) => Forbidden,
            },
        }
    }

    #[test]
    fn the_decision_is_what_the_table_of_cases_says_for_every_need_identity_and_library() {
        let all_needs = [
            Needs::Nothing,
            Needs::Session,
            Needs::Administrator,
            Needs::Reader(Where::Slug),
            Needs::Reader(Where::Asset),
            Needs::Shown(Where::Asset),
            Needs::Shown(Where::Album),
            Needs::Writer(Where::Slug),
            Needs::Writer(Where::Asset),
            Needs::Owner(Where::Slug),
            Needs::CollectLink,
            Needs::CollectUpload,
        ];
        let family = library_id(1);
        let mut cases = 0;
        for needs in all_needs {
            for (who, identity) in identities() {
                for library in [Some(&family), None] {
                    for shown in [false, true] {
                        assert_eq!(
                            decide(needs, identity.as_ref(), library, None, shown),
                            expected(needs, who, library.is_some(), shown),
                            "{needs:?} for {who} with library {library:?}, shown {shown}"
                        );
                        cases += 1;
                    }
                }
            }
        }
        assert_eq!(cases, 12 * 7 * 2 * 2);
    }

    #[test]
    fn a_member_is_told_not_found_for_a_library_it_has_no_grant_on_and_not_allowed_below_its_level() {
        let reader = Identity::Account(Arc::new(account(2, Role::Member, &[(1, Level::Reader)])));
        let family = library_id(1);
        let trips = library_id(2);
        let needs = Needs::Writer(Where::Slug);
        assert_eq!(decide(needs, Some(&reader), Some(&trips), None, false), Decision::NotFound);
        assert_eq!(decide(needs, Some(&reader), Some(&family), None, false), Decision::Forbidden);
        assert_eq!(
            decide(Needs::Reader(Where::Slug), Some(&reader), Some(&family), None, false),
            Decision::Allow
        );
    }

    #[test]
    fn being_shown_an_album_lets_a_member_read_what_it_names_and_nothing_else_of_the_library() {
        let outsider = Identity::Account(Arc::new(account(2, Role::Member, &[(2, Level::Reader)])));
        let family = library_id(1);
        for needs in [Needs::Shown(Where::Asset), Needs::Shown(Where::Album)] {
            assert_eq!(
                decide(needs, Some(&outsider), Some(&family), None, true),
                Decision::AllowShown
            );
            assert_eq!(decide(needs, Some(&outsider), Some(&family), None, false), Decision::NotFound);
            assert_eq!(decide(needs, None, Some(&family), None, true), Decision::Unauthorized);
        }
        for needs in [
            Needs::Reader(Where::Slug),
            Needs::Reader(Where::Asset),
            Needs::Writer(Where::Slug),
            Needs::Writer(Where::Asset),
        ] {
            assert_eq!(
                decide(needs, Some(&outsider), Some(&family), None, true),
                Decision::NotFound,
                "{needs:?}: an album grant is never a library grant"
            );
        }
        // A reader of the library is let in by its grant, not by the album.
        let reader = Identity::Account(Arc::new(account(3, Role::Member, &[(1, Level::Reader)])));
        assert_eq!(
            decide(Needs::Shown(Where::Asset), Some(&reader), Some(&family), None, true),
            Decision::Allow
        );
    }

    #[test]
    fn open_and_administrators_own_every_library_and_a_member_has_its_grants() {
        let family = library_id(1);
        let trips = library_id(2);
        assert_eq!(Identity::Open.level(&trips), Some(Level::Owner));
        let admin = Identity::Account(Arc::new(account(1, Role::Administrator, &[(1, Level::Reader)])));
        assert_eq!(admin.level(&family), Some(Level::Owner));
        assert!(admin.is_administrator() && Identity::Open.is_administrator());
        let member = Identity::Account(Arc::new(account(2, Role::Member, &[(1, Level::Writer)])));
        assert_eq!(member.level(&family), Some(Level::Writer));
        assert_eq!(member.level(&trips), None);
        assert!(!member.is_administrator());
    }

    #[test]
    fn the_actor_is_web_while_open_and_names_the_account_otherwise() {
        assert_eq!(Identity::Open.actor(), "web");
        let anna = Identity::Account(Arc::new(account(7, Role::Member, &[])));
        assert_eq!(anna.actor(), format!("user:{}", AccountId::from_u128(7)));
    }

    fn owned_by(n: u128) -> UploadOwner {
        UploadOwner(Some(AccountId::from_u128(n).to_string()))
    }

    #[test]
    fn an_upload_is_not_found_for_anyone_but_its_creator() {
        let family = library_id(1);
        let creator = Identity::Account(Arc::new(account(2, Role::Member, &[(1, Level::Writer)])));
        let admin = Identity::Account(Arc::new(account(1, Role::Administrator, &[])));
        let other = Identity::Account(Arc::new(account(3, Role::Member, &[(1, Level::Owner)])));
        for needs in [Needs::Writer(Where::Upload), Needs::Reader(Where::Upload)] {
            let owner = owned_by(2);
            assert_eq!(
                decide(needs, Some(&creator), Some(&family), Some(&owner), false),
                Decision::Allow
            );
            for who in [&admin, &other, &Identity::Open] {
                assert_eq!(
                    decide(needs, Some(who), Some(&family), Some(&owner), false),
                    Decision::NotFound
                );
            }
            assert_eq!(decide(needs, Some(&creator), None, None, false), Decision::NotFound);
            assert_eq!(decide(needs, Some(&admin), None, None, false), Decision::NotFound);
            assert_eq!(
                decide(needs, None, Some(&family), Some(&owner), false),
                Decision::Unauthorized
            );
        }
        let own_admin = owned_by(1);
        assert_eq!(
            decide(
                Needs::Writer(Where::Upload),
                Some(&admin),
                Some(&family),
                Some(&own_admin),
                false
            ),
            Decision::Allow
        );
    }

    #[test]
    fn an_upload_made_without_an_account_is_only_for_requests_without_one() {
        let family = library_id(1);
        let anonymous = UploadOwner(None);
        let needs = Needs::Writer(Where::Upload);
        assert_eq!(
            decide(needs, Some(&Identity::Open), Some(&family), Some(&anonymous), false),
            Decision::Allow
        );
        let admin = Identity::Account(Arc::new(account(1, Role::Administrator, &[])));
        assert_eq!(
            decide(needs, Some(&admin), Some(&family), Some(&anonymous), false),
            Decision::NotFound
        );
        // And an account's upload is not for a request without one.
        assert_eq!(
            decide(needs, Some(&Identity::Open), Some(&family), Some(&owned_by(1)), false),
            Decision::NotFound
        );
    }

    #[test]
    fn a_creator_who_lost_write_access_is_refused() {
        let family = library_id(1);
        let owner = owned_by(2);
        let needs = Needs::Writer(Where::Upload);
        let reader = Identity::Account(Arc::new(account(2, Role::Member, &[(1, Level::Reader)])));
        assert_eq!(
            decide(needs, Some(&reader), Some(&family), Some(&owner), false),
            Decision::Forbidden
        );
        let none = Identity::Account(Arc::new(account(2, Role::Member, &[])));
        assert_eq!(
            decide(needs, Some(&none), Some(&family), Some(&owner), false),
            Decision::NotFound
        );
        assert_eq!(
            decide(
                Needs::Reader(Where::Upload),
                Some(&reader),
                Some(&family),
                Some(&owner),
                false
            ),
            Decision::Allow
        );
    }

    #[test]
    fn without_accounts_everyone_is_open_whatever_they_carry() {
        let auth = auth(vec![], false);
        let made_up = format!("{}={}", cookie_name(PORT), "a".repeat(64));
        for headers in [HeaderMap::new(), session(&auth, 1), cookies(&[&made_up])] {
            assert!(matches!(auth.identify(&headers, PORT), Some(Identity::Open)));
        }
    }

    #[test]
    fn with_accounts_only_a_valid_session_of_an_enabled_account_is_someone() {
        let mut disabled = account(2, Role::Member, &[]);
        disabled.disabled = true;
        let auth = auth(vec![account(1, Role::Administrator, &[]), disabled], false);
        assert_eq!(of(auth.identify(&session(&auth, 1), PORT)), Some(AccountId::from_u128(1)));
        assert!(auth.identify(&session(&auth, 2), PORT).is_none(), "a disabled account");
        assert!(
            auth.identify(&session(&auth, 3), PORT).is_none(),
            "an account not in the document"
        );
        let made_up = format!("{}={}", cookie_name(PORT), "a".repeat(64));
        assert!(auth.identify(&cookies(&[&made_up]), PORT).is_none(), "a made-up token");
        assert!(auth.identify(&HeaderMap::new(), PORT).is_none(), "no cookie");
    }

    #[test]
    fn an_account_removed_from_the_document_loses_its_session() {
        let auth = auth(
            vec![account(1, Role::Administrator, &[]), account(2, Role::Member, &[])],
            false,
        );
        let headers = session(&auth, 2);
        assert!(of(auth.identify(&headers, PORT)).is_some());
        auth.replace(doc(vec![account(1, Role::Administrator, &[])]));
        assert!(auth.identify(&headers, PORT).is_none());
    }

    #[test]
    fn with_no_login_a_session_is_its_account_and_anything_else_is_open() {
        let mut disabled = account(2, Role::Member, &[]);
        disabled.disabled = true;
        let auth = auth(vec![account(1, Role::Administrator, &[]), disabled], true);
        assert!(auth.no_login());
        assert_eq!(of(auth.identify(&session(&auth, 1), PORT)), Some(AccountId::from_u128(1)));
        let made_up = format!("{}={}", cookie_name(PORT), "a".repeat(64));
        for headers in [session(&auth, 2), session(&auth, 3), cookies(&[&made_up]), HeaderMap::new()] {
            assert!(matches!(auth.identify(&headers, PORT), Some(Identity::Open)));
        }
    }

    #[test]
    fn the_token_is_the_value_of_the_cookie_named_for_this_port() {
        let auth = auth(vec![], false);
        assert_eq!(cookie_name(PORT), "fotela_session_8470");
        assert_eq!(auth.libraries().len(), 2);
        let several = cookies(&["theme=dark; fotela_session_8470=abc ;other=1"]);
        assert_eq!(Auth::token(&several, PORT), Some("abc"));
        let other_port = cookies(&["fotela_session_8471=abc; fotela_session_84700=def"]);
        assert_eq!(Auth::token(&other_port, PORT), None);
        assert_eq!(Auth::token(&other_port, 8471), Some("abc"), "a request that came to 8471");
        let two_headers = cookies(&["theme=dark", "fotela_session_8470=second"]);
        assert_eq!(Auth::token(&two_headers, PORT), Some("second"));
        let first_wins = cookies(&["fotela_session_8470=one; fotela_session_8470=two"]);
        assert_eq!(Auth::token(&first_wins, PORT), Some("one"));
        assert_eq!(Auth::token(&HeaderMap::new(), PORT), None);
        assert_eq!(Auth::token(&cookies(&["fotela_session_8470="]), PORT), Some(""));
    }

    #[test]
    fn a_cookie_header_that_is_not_text_is_skipped() {
        let mut headers = HeaderMap::new();
        headers.append(header::COOKIE, HeaderValue::from_bytes(b"fotela_session_8470=\xff").unwrap());
        headers.append(header::COOKIE, HeaderValue::from_static("fotela_session_8470=later"));
        assert_eq!(Auth::token(&headers, PORT), Some("later"));
    }

    /// A well-formed device token, different for each `n`.
    fn device_token(n: u128) -> String {
        format!("fd1_{n:064x}")
    }

    /// A device of account `account`, numbered `n`, whose token is `token`.
    fn device(n: u128, account: u128, token: &str) -> Device {
        Device {
            device_id: DeviceId::from_u128(n),
            account_id: AccountId::from_u128(account),
            name: format!("Phone {n}"),
            token: device_token_hash(token),
            created: Timestamp::from_unix_seconds(0),
            by: None,
            extra: BTreeMap::new(),
        }
    }

    fn with_devices(accounts: Vec<Account>, devices: Vec<Device>) -> AccountsDoc {
        AccountsDoc {
            accounts,
            devices,
            ..AccountsDoc::empty()
        }
    }

    fn authorization(values: &[&[u8]]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(header::AUTHORIZATION, HeaderValue::from_bytes(value).unwrap());
        }
        headers
    }

    fn bearer(token: &str) -> HeaderMap {
        authorization(&[format!("Bearer {token}").as_bytes()])
    }

    fn group(n: u128, members: &[u128], grants: &[(u128, Level)]) -> fotela_protocol::Group {
        fotela_protocol::Group {
            group_id: fotela_protocol::GroupId::from_u128(n),
            name: format!("Group {n}"),
            members: members.iter().map(|&m| AccountId::from_u128(m)).collect(),
            grants: account(0, Role::Member, grants).grants,
            extra: BTreeMap::new(),
        }
    }

    const LINK: &str = "01JDXT00000000000000000001";
    const OTHER_LINK: &str = "01JDXT00000000000000000002";

    fn row(link: &str, on: bool, ends: Option<&str>, removed: bool) -> fotela_core::CollectRow {
        fotela_core::CollectRow {
            link_id: link.into(),
            library_id: library_id(1),
            album_id: "01JDXA00000000000000000001".into(),
            ends: ends.map(str::to_owned),
            on,
            review: true,
            guests_see: false,
            removed,
            changed_at: "2026-01-01T00:00:00Z".into(),
            changed_by: "user:x".into(),
        }
    }

    fn secret() -> String {
        "ab".repeat(32)
    }

    fn guest_of(link: &str) -> GuestCheck {
        guest_check(
            Some((link.to_owned(), secret())),
            Some(&row(link, true, None, false)),
            Timestamp::from_unix_seconds(1_800_000_000),
        )
    }

    #[test]
    fn a_guest_cookie_is_one_link_and_a_secret_of_64_lower_case_hex_or_nothing() {
        let value = guest_cookie_value(LINK, &secret());
        let one = cookies(&[&format!("fotela_session_8470=x; {GUEST_COOKIE}={value}")]);
        assert_eq!(guest_cookie(&one), Some((LINK.to_owned(), secret())));
        let two = cookies(&[&format!("{GUEST_COOKIE}={value}"), &format!("{GUEST_COOKIE}={value}")]);
        assert_eq!(guest_cookie(&two), None, "two of them");
        for bad in [
            format!("{LINK}.{}", "AB".repeat(32)),
            format!("{LINK}.{}", "ab".repeat(31)),
            format!("not-a-link.{}", secret()),
            LINK.to_owned(),
            String::new(),
        ] {
            assert_eq!(guest_cookie(&cookies(&[&format!("{GUEST_COOKIE}={bad}")])), None, "{bad:?}");
        }
        assert_eq!(guest_cookie(&HeaderMap::new()), None);
        let made = new_guest_secret().unwrap();
        assert_eq!(made.len(), 64);
        assert_ne!(made, new_guest_secret().unwrap());
        assert_eq!(guest_id_of(&secret()).len(), 32);
        assert_ne!(guest_id_of(&secret()), guest_id_of(&made));
    }

    #[test]
    fn a_dead_link_is_answered_three_ways_and_no_cookie_is_no_guest() {
        let now = Timestamp::from_unix_seconds(1_800_000_000);
        let check = |r: Option<fotela_core::CollectRow>| guest_check(Some((LINK.to_owned(), secret())), r.as_ref(), now);
        let at = |g: &GuestCheck| decide_all(Needs::CollectLink, None, g, None, None, false, false);
        assert_eq!(at(&check(None)), Decision::NotFound);
        assert_eq!(at(&check(Some(row(LINK, true, None, true)))), Decision::NotFound, "removed");
        assert_eq!(at(&check(Some(row(OTHER_LINK, true, None, false)))), Decision::NotFound);
        assert_eq!(at(&check(Some(row(LINK, false, None, false)))), Decision::LinkOff);
        let past = Timestamp::from_unix_seconds(1_700_000_000).to_string();
        assert_eq!(at(&check(Some(row(LINK, true, Some(&past), false)))), Decision::LinkEnded);
        assert_eq!(at(&check(Some(row(LINK, true, Some("garbage"), false)))), Decision::LinkEnded);
        let later = Timestamp::from_unix_seconds(1_900_000_000).to_string();
        assert_eq!(at(&check(Some(row(LINK, true, Some(&later), false)))), Decision::Allow);
        assert_eq!(at(&GuestCheck::NoGuest), Decision::Unauthorized);
        let GuestCheck::Guest(guest) = guest_of(LINK) else { panic!() };
        assert_eq!(guest.guest_id, guest_id_of(&secret()));
        assert_eq!(guest.library_id, library_id(1));
    }

    #[test]
    fn a_guest_is_no_one_on_every_route_but_a_guests_and_an_account_is_no_one_on_those() {
        let guest = guest_of(LINK);
        let family = library_id(1);
        let admin = Identity::Account(Arc::new(account(1, Role::Administrator, &[])));
        for needs in [
            Needs::Session,
            Needs::Administrator,
            Needs::Reader(Where::Slug),
            Needs::Shown(Where::Asset),
            Needs::Writer(Where::Upload),
            Needs::Owner(Where::Slug),
        ] {
            assert_eq!(
                decide_all(needs, None, &guest, Some(&family), None, true, false),
                Decision::Unauthorized,
                "{needs:?}"
            );
        }
        assert_eq!(
            decide_all(Needs::Nothing, None, &guest, None, None, false, false),
            Decision::Allow
        );
        // An administrator, and Open, are no one on a guest route.
        for who in [&admin, &Identity::Open] {
            assert_eq!(
                decide_all(Needs::CollectLink, Some(who), &GuestCheck::NoGuest, None, None, false, false),
                Decision::Unauthorized
            );
        }
    }

    #[test]
    fn a_guests_upload_is_that_guests_only_and_never_an_accounts() {
        let GuestCheck::Guest(rose) = guest_of(LINK) else { panic!() };
        let mine = UploadOwner(Some(rose.owner()));
        let at =
            |g: &GuestCheck, upload: &UploadOwner| decide_all(Needs::CollectUpload, None, g, None, Some(upload), false, false);
        assert_eq!(at(&guest_of(LINK), &mine), Decision::Allow);
        // Another link's guest with the same secret, and another guest of the same link.
        assert_eq!(at(&guest_of(OTHER_LINK), &mine), Decision::NotFound);
        let other = guest_check(
            Some((LINK.to_owned(), "cd".repeat(32))),
            Some(&row(LINK, true, None, false)),
            Timestamp::from_unix_seconds(1_800_000_000),
        );
        assert_eq!(at(&other, &mine), Decision::NotFound);
        assert_eq!(
            at(&guest_of(LINK), &UploadOwner(Some("01JDXA00000000000000000009".into()))),
            Decision::NotFound
        );
        assert_eq!(at(&guest_of(LINK), &UploadOwner(None)), Decision::NotFound);
        // An account, administrators too, never reaches a guest's upload.
        for who in [
            Identity::Account(Arc::new(account(1, Role::Administrator, &[]))),
            Identity::Account(Arc::new(account(2, Role::Member, &[(1, Level::Owner)]))),
            Identity::Open,
        ] {
            for needs in [Needs::Reader(Where::Upload), Needs::Writer(Where::Upload)] {
                assert_eq!(
                    decide_all(
                        needs,
                        Some(&who),
                        &GuestCheck::NoGuest,
                        Some(&library_id(1)),
                        Some(&mine),
                        false,
                        false
                    ),
                    Decision::NotFound
                );
            }
        }
    }

    #[test]
    fn a_guests_file_that_waits_is_reached_only_by_a_writer_of_its_library() {
        let family = library_id(1);
        let at = |who: &Identity, needs: Needs, shown: bool| {
            decide_all(needs, Some(who), &GuestCheck::NoGuest, Some(&family), None, shown, true)
        };
        let member = |level| Identity::Account(Arc::new(account(2, Role::Member, &[(1, level)])));
        let outsider = Identity::Account(Arc::new(account(3, Role::Member, &[])));
        let admin = Identity::Account(Arc::new(account(1, Role::Administrator, &[])));
        let read = Needs::Reader(Where::Asset);
        assert_eq!(at(&member(Level::Writer), read, false), Decision::Allow);
        assert_eq!(at(&member(Level::Owner), read, false), Decision::Allow);
        assert_eq!(at(&admin, read, false), Decision::Allow);
        assert_eq!(at(&Identity::Open, read, false), Decision::Allow);
        assert_eq!(at(&member(Level::Reader), read, false), Decision::NotFound);
        assert_eq!(at(&outsider, Needs::Shown(Where::Asset), true), Decision::NotFound);
        // Not waiting: as before.
        assert_eq!(
            decide_all(
                read,
                Some(&member(Level::Reader)),
                &GuestCheck::NoGuest,
                Some(&family),
                None,
                false,
                false
            ),
            Decision::Allow
        );
    }

    #[test]
    fn an_owner_route_admits_an_administrator_and_an_owner_and_refuses_a_writer() {
        let family = library_id(1);
        let at = |who: Identity| decide(Needs::Owner(Where::Slug), Some(&who), Some(&family), None, false);
        let member = |grants: &[(u128, Level)]| Identity::Account(Arc::new(account(2, Role::Member, grants)));
        assert_eq!(
            at(Identity::Account(Arc::new(account(1, Role::Administrator, &[])))),
            Decision::Allow
        );
        assert_eq!(at(Identity::Open), Decision::Allow);
        assert_eq!(at(member(&[(1, Level::Owner)])), Decision::Allow);
        assert_eq!(at(member(&[(1, Level::Writer)])), Decision::Forbidden);
        assert_eq!(at(member(&[(2, Level::Owner)])), Decision::NotFound);
        assert_eq!(Needs::Owner(Where::Slug).name(), "owner");
    }

    #[test]
    fn a_member_reads_through_its_group_until_it_leaves_and_an_identity_without_its_groups_is_not_found() {
        let family = library_id(1);
        let reads = |who: &Identity| decide(Needs::Reader(Where::Slug), Some(who), Some(&family), None, false);
        let mut ben = account(2, Role::Member, &[]);
        let mut doc = doc(vec![account(1, Role::Administrator, &[]), ben.clone()]);
        doc.groups.push(group(5, &[2], &[(1, Level::Writer)]));
        let auth = auth(vec![], false);
        auth.replace(doc.clone());
        assert_eq!(
            auth.groups_of(&ben.account_id),
            [fotela_protocol::GroupId::from_u128(5).to_string()]
        );

        // What the guard hands on counts the group.
        let token = auth.sessions().create(&ben, auth.now_ms());
        let headers = cookies(&[&format!("{}={token}", cookie_name(PORT))]);
        let guarded = auth.identify(&headers, PORT).unwrap();
        assert_eq!(guarded.level(&family), Some(Level::Writer));
        assert_eq!(reads(&guarded), Decision::Allow);
        assert_eq!(
            decide(Needs::Owner(Where::Slug), Some(&guarded), Some(&family), None, false),
            Decision::Forbidden
        );
        // Built as an older build would, from the account alone: the group is not counted.
        let older = Identity::Account(Arc::new(ben.clone()));
        assert_eq!(reads(&older), Decision::NotFound);

        // Having left the library, the group's grant on it is not the member's any more.
        ben.left.push(family.clone());
        doc.accounts[1] = ben;
        auth.replace(doc);
        let guarded = auth.identify(&headers, PORT).unwrap();
        assert_eq!(reads(&guarded), Decision::NotFound);
    }

    #[test]
    fn a_device_token_carries_its_accounts_group_grants() {
        let auth = auth(vec![], false);
        let mut doc = with_devices(
            vec![account(1, Role::Administrator, &[]), account(2, Role::Member, &[])],
            vec![device(20, 2, &device_token(2))],
        );
        doc.groups.push(group(5, &[2], &[(2, Level::Owner)]));
        auth.replace(doc);
        let who = auth.device(&device_token(2)).unwrap();
        assert_eq!(who.level(&library_id(2)), Some(Level::Owner));
        assert_eq!(who.level(&library_id(1)), None);
    }

    #[test]
    fn a_bearer_token_of_an_enabled_accounts_device_is_that_account() {
        let auth = auth(vec![], false);
        auth.replace(with_devices(
            vec![account(1, Role::Administrator, &[]), account(2, Role::Member, &[])],
            vec![device(10, 1, &device_token(1)), device(20, 2, &device_token(2))],
        ));
        assert_eq!(of(auth.device(&device_token(2))), Some(AccountId::from_u128(2)));
        assert_eq!(
            of(auth.identify(&bearer(&device_token(1)), PORT)),
            Some(AccountId::from_u128(1))
        );
        assert_eq!(
            of(auth.identify(&bearer(&device_token(2)), PORT)),
            Some(AccountId::from_u128(2))
        );
    }

    #[test]
    fn a_bearer_token_is_never_open_also_with_no_login_and_also_without_accounts() {
        let unknown = device_token(9);
        let cases = [
            ("no accounts", auth(vec![], false)),
            ("no accounts, no login", auth(vec![], true)),
            ("accounts", auth(vec![account(1, Role::Administrator, &[])], false)),
            ("accounts, no login", auth(vec![account(1, Role::Administrator, &[])], true)),
        ];
        let mut seen = 0;
        for (what, auth) in &cases {
            for token in [unknown.as_str(), "", "fd1_", "not a token"] {
                assert!(auth.identify(&bearer(token), PORT).is_none(), "{what}: {token:?}");
                assert!(auth.device(token).is_none(), "{what}: {token:?}");
                seen += 1;
            }
            // Nor is the scheme with nothing after it, as it arrives.
            assert!(auth.identify(&authorization(&[b"Bearer"]), PORT).is_none(), "{what}: bare");
            // Two tokens are no one either.
            let two = authorization(&[format!("Bearer {unknown}").as_bytes(), b"Bearer x"]);
            assert!(auth.identify(&two, PORT).is_none(), "{what}: two");
            // The control: without a token the same server is open.
            if *what != "accounts" {
                assert!(
                    matches!(auth.identify(&HeaderMap::new(), PORT), Some(Identity::Open)),
                    "{what}"
                );
            }
        }
        assert_eq!(seen, 4 * 4);
    }

    #[test]
    fn a_token_of_a_disabled_or_missing_account_is_no_one() {
        let mut disabled = account(2, Role::Member, &[]);
        disabled.disabled = true;
        let auth = auth(vec![], false);
        auth.replace(with_devices(
            vec![account(1, Role::Administrator, &[]), disabled],
            vec![device(20, 2, &device_token(2)), device(30, 3, &device_token(3))],
        ));
        assert!(auth.identify(&bearer(&device_token(2)), PORT).is_none(), "a disabled account");
        assert!(
            auth.identify(&bearer(&device_token(3)), PORT).is_none(),
            "an account not in the document"
        );
        assert_eq!(auth.last_used(&DeviceId::from_u128(20)), None);
        assert_eq!(auth.last_used(&DeviceId::from_u128(30)), None);
    }

    #[test]
    fn a_token_that_does_not_look_like_one_is_no_one_and_is_not_looked_up() {
        // Devices whose stored hashes are of strings that are not tokens: were
        // they hashed and looked up, they would be found.
        let wrong = [
            "fd1_short".to_owned(),
            format!("fd2_{}", "a".repeat(64)),
            format!("fd1_{}", "a".repeat(65)),
            format!("fd1_{}", "a".repeat(63)),
            format!("FD1_{}", "a".repeat(64)),
            "a".repeat(68),
        ];
        let auth = auth(vec![], false);
        auth.replace(with_devices(
            vec![account(1, Role::Administrator, &[])],
            wrong.iter().enumerate().map(|(i, t)| device(10 + i as u128, 1, t)).collect(),
        ));
        for (i, token) in wrong.iter().enumerate() {
            assert!(auth.device(token).is_none(), "{token:?}");
            assert!(auth.identify(&bearer(token), PORT).is_none(), "{token:?}");
            assert_eq!(auth.last_used(&DeviceId::from_u128(10 + i as u128)), None);
        }
        assert_eq!(wrong.len(), 6);
    }

    #[test]
    fn the_scheme_is_matched_without_regard_to_case_and_the_token_is_trimmed() {
        let auth = auth(vec![], false);
        let token = device_token(1);
        let mut cases = 0;
        for value in [
            format!("Bearer {token}"),
            format!("bearer {token}"),
            format!("BEARER {token}"),
            format!("bEaReR {token}"),
            format!("Bearer    {token}"),
            format!("Bearer {token}   "),
            format!("bearer   {token}  "),
            format!("Bearer\t{token}\t"),
        ] {
            assert_eq!(
                auth.carried(&authorization(&[value.as_bytes()])),
                Carried::Token(&token),
                "{value:?}"
            );
            cases += 1;
        }
        assert_eq!(cases, 8);
        // The scheme with nothing after it, as the HTTP parser delivers `Bearer `:
        // an empty token, which is no one, not no token.
        for value in [b"Bearer".as_slice(), b"bearer", b"BEARER  ", b"Bearer \t "] {
            let headers = authorization(&[value]);
            assert_eq!(auth.carried(&headers), Carried::Token(""), "{value:?}");
            assert!(auth.identify(&headers, PORT).is_none(), "{value:?}");
        }
        auth.replace(with_devices(
            vec![account(1, Role::Administrator, &[])],
            vec![device(10, 1, &token)],
        ));
        let spaced = authorization(&[format!("BEARER   {token} ").as_bytes()]);
        assert_eq!(of(auth.identify(&spaced, PORT)), Some(AccountId::from_u128(1)));
    }

    #[test]
    fn another_scheme_and_a_header_that_is_not_text_are_not_tokens() {
        let auth = auth(vec![], false);
        let token = device_token(1);
        let mut not_text = b"Bearer fd1_".to_vec();
        not_text.extend_from_slice(&[0xff; 64]);
        for value in [
            b"Basic YW5uYTpzZWNyZXQ=".as_slice(),
            format!("Token {token}").as_bytes(),
            format!("Bearer{token}").as_bytes(),
            format!("Bearers {token}").as_bytes(),
            b"Bear",
            b"",
            &not_text,
        ] {
            assert_eq!(
                auth.carried(&authorization(&[value])),
                Carried::NoToken,
                "{}",
                String::from_utf8_lossy(value)
            );
        }
        assert_eq!(auth.carried(&HeaderMap::new()), Carried::NoToken);
        // So a proxy's own password leaves the request as it was: open here.
        let basic = authorization(&[b"Basic YW5uYTpzZWNyZXQ="]);
        assert!(matches!(auth.identify(&basic, PORT), Some(Identity::Open)));
    }

    #[test]
    fn two_bearer_headers_are_several_and_a_basic_beside_a_bearer_is_one() {
        let auth = auth(vec![], false);
        let (one, two) = (device_token(1), device_token(2));
        let several = authorization(&[format!("Bearer {one}").as_bytes(), format!("bearer {two}").as_bytes()]);
        assert_eq!(auth.carried(&several), Carried::Several);
        let same_twice = authorization(&[format!("Bearer {one}").as_bytes(), format!("Bearer {one}").as_bytes()]);
        assert_eq!(auth.carried(&same_twice), Carried::Several);
        let basic_first = authorization(&[b"Basic YW5uYTpzZWNyZXQ=", format!("Bearer {one}").as_bytes()]);
        assert_eq!(auth.carried(&basic_first), Carried::Token(&one));
        let basic_after = authorization(&[format!("Bearer {one}").as_bytes(), b"Basic YW5uYTpzZWNyZXQ="]);
        assert_eq!(auth.carried(&basic_after), Carried::Token(&one));
        let mut not_text = b"Bearer ".to_vec();
        not_text.push(0xff);
        let beside_not_text = authorization(&[&not_text, format!("Bearer {one}").as_bytes()]);
        assert_eq!(auth.carried(&beside_not_text), Carried::Token(&one));
    }

    #[test]
    fn a_device_dropped_from_the_document_stops_working_at_once() {
        let auth = auth(vec![], false);
        let admin = account(1, Role::Administrator, &[]);
        auth.replace(with_devices(
            vec![admin.clone()],
            vec![device(10, 1, &device_token(1)), device(11, 1, &device_token(2))],
        ));
        assert!(of(auth.identify(&bearer(&device_token(1)), PORT)).is_some());
        auth.replace(with_devices(vec![admin], vec![device(11, 1, &device_token(2))]));
        assert!(auth.identify(&bearer(&device_token(1)), PORT).is_none());
        assert!(
            of(auth.identify(&bearer(&device_token(2)), PORT)).is_some(),
            "the other device"
        );
    }

    #[test]
    fn a_device_is_marked_used_when_its_token_is_and_not_before() {
        let auth = auth(vec![], false);
        auth.replace(with_devices(
            vec![account(1, Role::Administrator, &[])],
            vec![device(10, 1, &device_token(1)), device(11, 1, &device_token(2))],
        ));
        let (used, unused) = (DeviceId::from_u128(10), DeviceId::from_u128(11));
        assert_eq!(auth.last_used(&used), None);
        // Failed attempts and other ways in do not count.
        assert!(auth.identify(&bearer(&device_token(3)), PORT).is_none());
        assert!(of(auth.identify(&session(&auth, 1), PORT)).is_some());
        assert_eq!(auth.last_used(&used), None);
        let before = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        assert!(of(auth.identify(&bearer(&device_token(1)), PORT)).is_some());
        let after = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let seen = auth.last_used(&used).expect("marked").unix_seconds();
        assert!((before..=after).contains(&seen), "{before} <= {seen} <= {after}");
        assert_eq!(auth.last_used(&unused), None, "only the device whose token was used");
    }

    #[test]
    fn a_library_is_found_by_its_slug() {
        let auth = auth(vec![], false);
        assert_eq!(auth.library("trips").map(|l| l.library_id), Some(library_id(2)));
        assert!(auth.library("nowhere").is_none());
    }

    #[test]
    fn only_a_browser_on_this_computer_without_a_proxy_is_on_this_computer() {
        let here = |peer: &str, lines: &[(&str, &str)]| {
            let mut headers = HeaderMap::new();
            for (name, value) in lines {
                headers.append(
                    axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                    value.parse().unwrap(),
                );
            }
            on_this_computer(peer.parse().unwrap(), &headers)
        };
        for origin in [
            "http://127.0.0.1:8470",
            "http://localhost:5173",
            "http://LOCALHOST",
            "http://[::1]:8470",
            "https://127.0.0.2",
        ] {
            assert!(here("127.0.0.1", &[("origin", origin)]), "{origin}");
            assert!(here("::1", &[("origin", origin)]), "{origin}");
            assert!(here("::ffff:127.0.0.1", &[("origin", origin)]), "{origin}");
        }
        // Another computer, even with a loopback Origin.
        assert!(!here("192.168.1.20", &[("origin", "http://127.0.0.1:8470")]));
        // A loopback connection from a page reached by a name of the network: a proxy here, or a tunnel.
        for origin in [
            "http://192.168.1.10:8470",
            "https://photos.example.org",
            "http://localhost.example.org",
            "null",
            "file://",
        ] {
            assert!(!here("127.0.0.1", &[("origin", origin)]), "{origin}");
        }
        for proxy in ["forwarded", "x-forwarded-for", "x-forwarded-host", "x-real-ip"] {
            assert!(
                !here("127.0.0.1", &[("origin", "http://127.0.0.1:8470"), (proxy, "127.0.0.1")]),
                "{proxy}"
            );
        }
        assert!(!here("127.0.0.1", &[]));
        assert!(!here(
            "127.0.0.1",
            &[("origin", "http://127.0.0.1"), ("origin", "http://127.0.0.1")]
        ));
        // A GET carries no Origin: the Host stands for it, and the Origin wins when there is one.
        assert!(here("127.0.0.1", &[("host", "127.0.0.1:8470")]));
        assert!(here("::1", &[("host", "localhost:8470")]));
        assert!(!here("127.0.0.1", &[("host", "photos.example.org")]));
        assert!(!here(
            "127.0.0.1",
            &[("host", "127.0.0.1:8470"), ("origin", "https://photos.example.org")]
        ));
        assert!(!here(
            "127.0.0.1",
            &[("host", "127.0.0.1:8470"), ("x-forwarded-for", "192.168.1.20")]
        ));
    }
}

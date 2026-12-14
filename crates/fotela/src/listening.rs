//! Where `serve` listens and who may reach it (design §28; OpenSpec
//! `admin-console`, U3 and D8).
//!
//! A setting comes from the command line (`--port`, `--listen`, `--origin`,
//! `--trust-proxy`), or, when none of those is given, from the `[serve]`
//! table of `config.toml` (`fotela listen set`, or an administrator on the
//! page), or is the default, 127.0.0.1:8470. Whatever its source, it is
//! checked by [`Listening::check`] alone, so the page and `fotela listen set`
//! refuse what the command line refuses.

use crate::auth::Identity;
use crate::interim::Peer;
use crate::login::{bad_request, password_again};
use crate::origin::Origin;
use crate::serve::{App, Failure, Serving, fail_stop, only_keys};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::{Error, ServeSettings};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// Where `serve` listens when nothing says otherwise.
pub const DEFAULT_LISTEN: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8470);

/// A listening setting, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listening {
    /// The address and port to listen on; port 0 picks a free one.
    pub listen: SocketAddr,
    /// The names the server is reached by, besides the loopback ones.
    pub origins: Vec<Origin>,
    /// Reverse proxies whose forwarded client address is believed.
    pub trust_proxy: Vec<IpAddr>,
}

impl Listening {
    /// Check a setting as `serve` takes it: the one check of the command
    /// line, `config.toml`, `fotela listen set` and the page. `accounts`:
    /// whether an account exists; `no_login`: whether this run lets anyone in.
    /// `Err`: why not, in one sentence.
    pub fn check(
        listen: SocketAddr,
        origins: &[String],
        trust_proxy: Vec<IpAddr>,
        accounts: bool,
        no_login: bool,
    ) -> Result<Self, String> {
        let origins = origins.iter().map(|o| Origin::parse(o)).collect::<Result<Vec<_>, _>>()?;
        let this = Listening {
            listen,
            origins,
            trust_proxy,
        };
        if !listen.ip().is_loopback() && this.origins.is_empty() {
            return Err(format!(
                "listening on {listen}, an address other than this computer's, needs an origin (--origin): the name people will type to reach the server, e.g. http://nas.local:{}",
                listen.port()
            ));
        }
        if this.reachable() && !accounts {
            return Err(
                "other devices could reach this server and there is no account yet; create the first administrator with: fotela account create <login> --admin".into(),
            );
        }
        if this.reachable() && no_login {
            return Err(
                "--no-login lets anyone in as the administrator and cannot be used when other devices can reach the server"
                    .into(),
            );
        }
        Ok(this)
    }

    /// The default: this computer only, on 8470.
    pub fn default_setting() -> Self {
        Listening {
            listen: DEFAULT_LISTEN,
            origins: Vec::new(),
            trust_proxy: Vec::new(),
        }
    }

    /// Whether other devices can reach the server: it listens on an address
    /// other than this computer's, or is reached by a name that is not a
    /// loopback name (a reverse proxy on this computer).
    pub fn reachable(&self) -> bool {
        !self.listen.ip().is_loopback() || self.origins.iter().any(|o| !o.loopback)
    }

    /// As the `[serve]` table of `config.toml` keeps it.
    pub fn saved(&self) -> ServeSettings {
        ServeSettings {
            listen: self.listen,
            origins: self.origins.iter().map(|o| o.text.clone()).collect(),
            trust_proxy: self.trust_proxy.clone(),
            // The share address is not part of a listening setting: whoever saves one carries it over.
            share_listen: None,
            share_origins: Vec::new(),
        }
    }

    /// The share address `at`, checked as a guest door: the refusals of the
    /// listening address ([`Listening::check`]), for the proxies of `main`
    /// (a proxy in front of the server is in front of this address too), and
    /// that it is not the address of the server itself nor reached without
    /// a login. One check for the command line, `config.toml` and the page.
    pub fn check_share(
        at: SocketAddr,
        origins: &[String],
        main: &Listening,
        accounts: bool,
        no_login: bool,
    ) -> Result<Self, String> {
        if no_login {
            return Err(
                "the share address cannot be used with --no-login: the people who use it are not the administrator".into(),
            );
        }
        if at.port() != 0 && at.port() == main.listen.port() {
            return Err("the share address is the address of the server itself: give the guests a port of their own".into());
        }
        Listening::check(at, origins, main.trust_proxy.clone(), accounts, no_login)
    }

    /// The named origins' texts.
    pub fn origin_texts(&self) -> Vec<String> {
        self.origins.iter().map(|o| o.text.clone()).collect()
    }
}

/// Where a listening value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// This flag of the command line.
    Flag(&'static str),
    /// The `[serve]` table of `config.toml`.
    Saved,
    /// Nothing said it: the built-in value.
    Default,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::Flag(_) => "flag",
            Source::Saved => "saved",
            Source::Default => "default",
        }
    }

    /// `{"from"}`, and `"flag"`, the flag's name, when it came from one.
    pub(crate) fn answer(self, value: serde_json::Value) -> serde_json::Value {
        let mut out = serde_json::json!({ "value": value, "from": self.name() });
        if let Source::Flag(flag) = self {
            out["flag"] = flag.into();
        }
        out
    }
}

/// Where each part of a setting came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sources {
    pub listen: Source,
    pub origins: Source,
    pub trust_proxy: Source,
}

impl Sources {
    /// A setting of the command line: `listen_flag` is `--listen` or `--port`.
    pub fn flags(listen_flag: &'static str, origins: bool, trust_proxy: bool) -> Self {
        let given = |yes: bool, flag| if yes { Source::Flag(flag) } else { Source::Default };
        Sources {
            listen: Source::Flag(listen_flag),
            origins: given(origins, "--origin"),
            trust_proxy: given(trust_proxy, "--trust-proxy"),
        }
    }

    pub fn all(source: Source) -> Self {
        Sources {
            listen: source,
            origins: source,
            trust_proxy: source,
        }
    }

    /// The flag the setting was given with, when the command line gave it:
    /// then it is not changed from the page.
    pub fn flag(&self) -> Option<&'static str> {
        match self.listen {
            Source::Flag(flag) => Some(flag),
            Source::Saved | Source::Default => None,
        }
    }
}

/// What the server answers to, made from a setting and the address it
/// bound: the names it is reached by, the page it takes changes from and the
/// proxies it believes. Replaced whole when the setting changes
/// ([`ReachCell::put`]); a request reads it once.
pub(crate) struct Reach {
    /// The setting, `listen` with the port actually bound; while a change
    /// waits to be kept, the new one.
    pub(crate) setting: Listening,
    pub(crate) from: Sources,
    /// The `Host` values this server answers to.
    pub(crate) hosts: Vec<String>,
    /// The `Origin` values a change is taken from: this server's own page.
    pub(crate) origins: Vec<String>,
    /// What a request for a `Host` this server does not answer to is told.
    pub(crate) host_refusal: &'static str,
    /// The proxies whose forwarded client address is believed.
    pub(crate) proxies: Vec<IpAddr>,
    /// A change made from the page that waits to be kept.
    pub(crate) pending: Option<Pending>,
}

impl Reach {
    /// What a server with `setting`, bound to `bound`, answers to.
    pub(crate) fn new(mut setting: Listening, bound: SocketAddr, from: Sources) -> Self {
        let port = bound.port();
        setting.listen = bound;
        let host_refusal = if setting.origins.is_empty() && bound.ip().is_loopback() {
            "this server only answers on localhost"
        } else {
            "this server is not reached by that name"
        };
        let loopback = [
            format!("127.0.0.1:{port}"),
            format!("localhost:{port}"),
            format!("[::1]:{port}"),
        ];
        let hosts = (loopback.iter().cloned())
            .chain(setting.origins.iter().map(|o| o.host.clone()))
            .collect();
        let origins = (loopback.iter().map(|host| format!("http://{host}")))
            .chain(setting.origins.iter().map(|o| o.text.clone()))
            .collect();
        Reach {
            proxies: setting.trust_proxy.clone(),
            setting,
            from,
            hosts,
            origins,
            host_refusal,
            pending: None,
        }
    }

    /// While the change `id` from `before` to `after` waits to be kept, until
    /// `ends`: the server answers to both, as each would, so that the page
    /// that made it keeps working where it is while it goes to the new address.
    fn trying(before: Arc<Reach>, after: Arc<Reach>, id: u64, ends: tokio::time::Instant) -> Self {
        fn both<T: Clone + PartialEq>(first: &[T], then: &[T]) -> Vec<T> {
            let mut all = first.to_vec();
            all.extend(then.iter().filter(|t| !first.contains(t)).cloned());
            all
        }
        Reach {
            setting: after.setting.clone(),
            from: after.from,
            hosts: both(&after.hosts, &before.hosts),
            origins: both(&after.origins, &before.origins),
            host_refusal: after.host_refusal,
            proxies: both(&after.proxies, &before.proxies),
            pending: Some(Pending {
                id,
                before,
                after,
                ends,
                share: None,
            }),
        }
    }

    /// This, as a change that also moves the share address: `share`.
    fn sharing(mut self, share: ShareMove) -> Self {
        if let Some(pending) = &mut self.pending {
            pending.share = Some(share);
        }
        self
    }

    /// Whether a page at `origin` reaches the server answering to this:
    /// by one of its names, or through loopback when it listens there.
    fn answers(&self, origin: &Origin) -> bool {
        let listen = self.setting.listen.ip();
        let takes_loopback = listen.is_loopback() || listen.is_unspecified();
        self.setting.origins.iter().any(|o| o.text == origin.text)
            || (origin.loopback && takes_loopback && self.origins.contains(&origin.text))
    }
}

/// A listening change made from the page and not kept yet. The server
/// listens where it did and where it was asked to, and answers to both,
/// until the page keeps the change from the new address
/// (`POST /api/admin/listen/confirm`) or the time runs out and it goes back
/// on its own: a setting nobody can reach is undone without a restart.
/// Nothing is saved until it is kept, so a server stopped meanwhile starts
/// as it was.
pub(crate) struct Pending {
    /// Which change: the timer that undoes it undoes no other.
    id: u64,
    pub(crate) before: Arc<Reach>,
    pub(crate) after: Arc<Reach>,
    /// When it goes back.
    ends: tokio::time::Instant,
    /// What the change does to the share address, when it says anything of it.
    pub(crate) share: Option<ShareMove>,
}

/// A change of the share address that waits to be kept with the listening
/// one: what answered guests before, and what will.
#[derive(Clone)]
pub(crate) struct ShareMove {
    pub(crate) before: Option<Arc<Reach>>,
    pub(crate) after: Option<Arc<Reach>>,
    /// Whether a listener was made for it, the one from before staying served.
    swapped: bool,
}

impl ShareMove {
    /// The share address as the server answers to it until the change is
    /// kept: both, as each would, when there was one and there is one; the old
    /// one while it is being taken away; the new one alone when it is added.
    fn meanwhile(&self, id: u64, ends: tokio::time::Instant) -> Option<Arc<Reach>> {
        match (&self.before, &self.after) {
            (Some(before), Some(after)) => Some(Arc::new(Reach::trying(before.clone(), after.clone(), id, ends))),
            (Some(before), None) => Some(before.clone()),
            (None, after) => after.clone(),
        }
    }
}

impl Pending {
    /// Seconds until it goes back, rounded up.
    pub(crate) fn seconds_left(&self) -> u64 {
        let left = self.ends.saturating_duration_since(tokio::time::Instant::now());
        left.as_secs() + u64::from(left.subsec_nanos() > 0)
    }

    /// Why a request that came to `local`, for `host` and from `origin`
    /// (`None`: it has none, as a page's reads have none), cannot keep the
    /// change: it must reach the server as the new setting alone will be
    /// reached, so that the next request, once the old is let go, is answered.
    pub(crate) fn refusal(&self, local: SocketAddr, host: Option<&str>, origin: Option<&str>) -> Option<String> {
        let after = &self.after;
        let listen = after.setting.listen;
        let on = local.port() == listen.port()
            && (listen.ip().is_unspecified() || listen.ip().to_canonical() == local.ip().to_canonical());
        let among = |list: &[String], value: &str| list.iter().any(|a| a.eq_ignore_ascii_case(value));
        let named = host.is_some_and(|h| among(&after.hosts, h)) && origin.is_none_or(|o| among(&after.origins, o));
        (!on || !named).then(|| {
            format!(
                "keep this setting from a page that reaches the server where it now listens, {listen}, by a name it answers to ({}); this one came to {local}",
                after.origins.join(", ")
            )
        })
    }
}

/// The one [`Reach`] of a server, shared by everything that reads it.
#[derive(Clone)]
pub(crate) struct ReachCell(Arc<RwLock<Arc<Reach>>>);

impl ReachCell {
    pub(crate) fn new(reach: Reach) -> Self {
        ReachCell(Arc::new(RwLock::new(Arc::new(reach))))
    }

    /// What the server answers to now.
    pub(crate) fn now(&self) -> Arc<Reach> {
        // A holder that panicked leaves a whole value: it is replaced in one assignment.
        self.0.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    fn put(&self, reach: Arc<Reach>) {
        *self.0.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = reach;
    }
}

/// The listeners the server takes connections on. The lock is held for the
/// whole of a change, of its keeping and of its undoing, so each is made
/// alone and the reach always says what is listened on.
pub(crate) struct Listeners {
    now: tokio::sync::Mutex<Listened>,
    /// How long a change waits to be kept.
    keep: Duration,
}

#[derive(Default)]
struct Listened {
    serving: Option<Serving>,
    /// While a change that moved the address waits to be kept: the listener
    /// from before it, still served.
    before: Option<Serving>,
    /// The share address's listener.
    share: Option<Serving>,
    /// While a change that moved the share address waits to be kept: the
    /// listener from before it, still served.
    share_before: Option<Serving>,
    /// The changes made, which number them.
    changes: u64,
}

impl Listeners {
    /// `keep`: how long a change waits to be kept ([`fotela_core::Tuning::listen_keep_ms`]).
    pub(crate) fn new(keep: Duration) -> Self {
        Listeners {
            now: Default::default(),
            keep,
        }
    }

    /// The first listener, served from the start.
    pub(crate) async fn begin(&self, serving: Serving) {
        self.now.lock().await.serving = Some(serving);
    }

    /// The share address's listener, served from the start.
    pub(crate) async fn begin_share(&self, serving: Serving) {
        self.now.lock().await.share = Some(serving);
    }
}

/// Where a page that is at `asked` goes once the server answers to `after`
/// rather than `before`. When the page reached the old port by its number
/// and the port moves: the same name on the new port, when `after` answers
/// there; else, through loopback, a name of the setting; else nowhere, and
/// `Err` says which origin to add. Otherwise: where it is, when `after`
/// answers there (a proxy's name keeps its port), else the first name
/// `after` is reached by, or this computer. Never a place `after` does not
/// answer.
fn destination(asked: Option<&str>, before: &Reach, after: &Reach) -> Result<String, String> {
    let listen = after.setting.listen;
    let asked = asked.and_then(|text| Origin::parse(text).ok());
    if let Some(asked) = &asked {
        let (was, port) = (before.setting.listen.port(), listen.port());
        let moved = (asked.port == was && port != was).then(|| asked.with_port(port)).flatten();
        match moved {
            Some(moved) if after.answers(&moved) => return Ok(moved.text),
            // Through loopback the page goes to a name of the setting
            // instead: none could be added that would take it there.
            Some(moved) if !asked.loopback => {
                return Err(format!(
                    "this page is at {}, so on port {port} it would be at {}, which the setting does not name: add {} to the origins",
                    asked.text, moved.text, moved.text
                ));
            }
            Some(_) => {}
            None if after.answers(asked) => return Ok(asked.text.clone()),
            None => {}
        }
    }
    let takes_loopback = listen.ip().is_loopback() || listen.ip().is_unspecified();
    Ok(match after.setting.origins.first() {
        Some(first) if !asked.as_ref().is_some_and(|a| a.loopback && takes_loopback) => first.text.clone(),
        _ => local_url(listen),
    })
}

/// Why `to` cannot be listened on, for a person: the system's reason, and
/// what to do when it is the address the server listens on now, `at`,
/// that holds the port.
fn bind_refusal(to: SocketAddr, at: SocketAddr, e: &std::io::Error) -> String {
    let shared = to.port() == at.port() && (to.ip().is_unspecified() || at.ip().is_unspecified());
    if e.kind() == std::io::ErrorKind::AddrInUse && shared {
        format!(
            "cannot listen on {to} while the server listens on {at}: they share port {} and this system does not let both be listened on at once. Move to another port first, and from there to {to}",
            to.port()
        )
    } else {
        format!("cannot listen on {to}: {e}")
    }
}

/// What a change asked while another waits to be kept is told.
fn waiting(pending: &Pending) -> Failure {
    let refused = format!(
        "the change to {} waits to be kept from there, and goes back in {} s if it is not; change it again after that",
        pending.after.setting.listen,
        pending.seconds_left()
    );
    Failure(StatusCode::CONFLICT, refused.into())
}

/// `POST /api/admin/listen` `{"listen", "origins", "trust_proxy", "password"}`
/// and, optionally, `"share_listen"` (an address, or `null` to take the share
/// address away) and `"share_origins"` (absent: left as they are):
/// listen elsewhere, as `fotela listen set` saves it, once the page keeps
/// it. The new address is bound while the old one still serves; then the
/// server answers to both and listens on both ([`Pending`]) until the page
/// keeps the change from the new address, within
/// [`listen_keep_ms`](fotela_core::Tuning::listen_keep_ms), or it goes back.
/// A setting given on the command line is not changed here (409), nor while
/// another change waits (409). 200 `{"origin", "listen", "origins",
/// "trust_proxy", "keep_within_s"}`: `origin` is where the page goes now. A
/// session lasts unless the port changed: the cookie's name follows the port
/// each request came to. The share address moves with it, binding beside the
/// old and kept or gone back with it; it is kept from a page at the new
/// listening address, as the share address has no page. A share address given
/// with `--share-listen` is not changed here either (409). The answer then
/// also says `"share_listen"` (or `null`) and `"share_origins"`.
pub(crate) async fn change(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(Peer { addr: peer, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Asked {
        listen,
        origins,
        trust_proxy,
        password,
        share_listen,
        share_origins,
    } = match parse_change(&body) {
        Ok(asked) => asked,
        Err(message) => return bad_request(message),
    };
    let reach = app.reach();
    if let Some(flag) = reach.from.flag() {
        let refused = format!(
            "the server was started with {flag}, so where it listens is the command line's for this run; start it without --port, --listen, --origin and --trust-proxy to change it here"
        );
        return Failure(StatusCode::CONFLICT, refused.into()).into_response();
    }
    if let Some(pending) = &reach.pending {
        return waiting(pending).into_response();
    }
    let accounts = !app.auth.accounts().accounts.is_empty();
    let setting = match Listening::check(listen, &origins, trust_proxy, accounts, app.auth.no_login()) {
        Ok(setting) => setting,
        Err(message) => return bad_request(message),
    };
    // Checked now: it would be refused only once kept, when saved.
    if setting.listen.port() == 0 {
        return bad_request(fotela_core::PORT_ZERO.into());
    }
    let share = match share_setting(&app, &setting, share_listen, share_origins, accounts) {
        Ok(share) => share,
        Err(failure) => return failure.into_response(),
    };
    let refused = "log in to change where the server listens; without a login, stop the server and run `fotela listen set`";
    if let Some(refusal) = password_again(&app, &identity, peer, &headers, password, refused).await {
        return refusal;
    }
    let hold = match app.jobs.hold() {
        Ok(hold) => hold,
        Err(running) => return Failure(StatusCode::CONFLICT, running.into()).into_response(),
    };
    let asked = headers
        .get(axum::http::header::ORIGIN)
        .and_then(|o| o.to_str().ok())
        .map(str::to_owned);
    // A task of its own: a client that goes away leaves the server
    // listening where its reach says.
    let tried = tokio::spawn(async move {
        let _hold = hold;
        let mut listened = app.listeners.now.lock().await;
        try_out(&app, &mut listened, setting, share, asked.as_deref()).await
    });
    match tried.await {
        Ok(Ok(answer)) => ([(axum::http::header::CACHE_CONTROL, "no-store")], Json(answer)).into_response(),
        Ok(Err(failure)) => failure.into_response(),
        Err(_) => Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()).into_response(),
    }
}

/// What a change asks for.
struct Asked {
    listen: SocketAddr,
    origins: Vec<String>,
    trust_proxy: Vec<IpAddr>,
    password: String,
    /// Absent: the share address is left alone; `Some(None)`: taken away.
    share_listen: Option<Option<SocketAddr>>,
    /// Absent: the names it has stay.
    share_origins: Option<Vec<String>>,
}

fn parse_change(body: &[u8]) -> Result<Asked, String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    only_keys(
        object,
        &[
            "listen",
            "origins",
            "trust_proxy",
            "password",
            "share_listen",
            "share_origins",
        ],
    )?;
    let text = |name: &str| match object.get(name) {
        Some(serde_json::Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(format!("\"{name}\" is not a string")),
        None => Err(format!("\"{name}\" is missing")),
    };
    let list = |name: &str, items: &serde_json::Value| -> Result<Vec<String>, String> {
        let not = || format!("\"{name}\" is not a list of strings");
        let items = items.as_array().ok_or_else(not)?;
        items.iter().map(|i| i.as_str().map(str::to_owned).ok_or_else(not)).collect()
    };
    let texts = |name: &str| -> Result<Vec<String>, String> {
        list(name, object.get(name).ok_or_else(|| format!("\"{name}\" is missing"))?)
    };
    let address = |what: &str| -> Result<SocketAddr, String> {
        what.parse()
            .map_err(|_| format!("{what:?} is not an address and port, e.g. 0.0.0.0:8470"))
    };
    let listen = address(&text("listen")?)?;
    let trust_proxy = (texts("trust_proxy")?.iter())
        .map(|p| p.parse().map_err(|_| format!("{p:?} is not an address")))
        .collect::<Result<_, _>>()?;
    let share_listen = match object.get("share_listen") {
        None => None,
        Some(serde_json::Value::Null) => Some(None),
        Some(serde_json::Value::String(s)) => Some(Some(address(s)?)),
        Some(_) => return Err("\"share_listen\" is not a string or null".into()),
    };
    let share_origins = object.get("share_origins").map(|v| list("share_origins", v)).transpose()?;
    Ok(Asked {
        listen,
        origins: texts("origins")?,
        trust_proxy,
        password: text("password")?,
        share_listen,
        share_origins,
    })
}

/// What the request makes of the share address, checked: `None` when it says
/// nothing of it, `Some(None)` to take it away, else the setting. `Err`: the
/// answer. `setting`: the listening setting it comes with, the new one.
fn share_setting(
    app: &Arc<App>,
    setting: &Listening,
    listen: Option<Option<SocketAddr>>,
    origins: Option<Vec<String>>,
    accounts: bool,
) -> Result<Option<Option<Listening>>, Failure> {
    if listen.is_none() && origins.is_none() {
        return Ok(None);
    }
    let now = app.share();
    if let Some(flag) = now.as_ref().and_then(|share| share.from.flag()) {
        let refused = format!(
            "the server was started with {flag}, so where it serves guests is the command line's for this run; start it without --share-listen and --share-origin to change it here"
        );
        return Err(Failure(StatusCode::CONFLICT, refused.into()));
    }
    let (at, names) = match (listen, origins) {
        (Some(None), None) => return Ok(Some(None)),
        (Some(None), Some(names)) if names.is_empty() => return Ok(Some(None)),
        (Some(None), Some(_)) => {
            return Err(Failure(
                StatusCode::BAD_REQUEST,
                "\"share_origins\" names a share address that \"share_listen\" takes away".into(),
            ));
        }
        (Some(Some(at)), names) => {
            let kept = || now.as_ref().map(|share| share.setting.origin_texts()).unwrap_or_default();
            (at, names.unwrap_or_else(kept))
        }
        (None, names) => match &now {
            Some(share) => (share.setting.listen, names.unwrap_or_default()),
            None => {
                return Err(Failure(
                    StatusCode::BAD_REQUEST,
                    "there is no share address to give names to; send \"share_listen\" too".into(),
                ));
            }
        },
    };
    let checked = Listening::check_share(at, &names, setting, accounts, app.auth.no_login())
        .map_err(|why| Failure(StatusCode::BAD_REQUEST, why.into()))?;
    if checked.listen.port() == 0 {
        return Err(Failure(StatusCode::BAD_REQUEST, fotela_core::PORT_ZERO.into()));
    }
    Ok(Some(Some(checked)))
}

/// Bind, then answer to both settings and serve both listeners until the
/// change is kept or undone; on a failure, nothing has changed.
async fn try_out(
    app: &Arc<App>,
    listened: &mut Listened,
    setting: Listening,
    share: Option<Option<Listening>>,
    asked: Option<&str>,
) -> Result<serde_json::Value, Failure> {
    let before = app.reach();
    if let Some(pending) = &before.pending {
        return Err(waiting(pending));
    }
    let at = before.setting.listen;
    let listen = setting.listen;
    let after = Reach::new(setting, listen, Sources::all(Source::Saved));
    let origin = destination(asked, &before, &after).map_err(|message| Failure(StatusCode::BAD_REQUEST, message.into()))?;
    let listener = if listen == at {
        None
    } else {
        let bound = tokio::net::TcpListener::bind(listen).await;
        Some(bound.map_err(|e| Failure(StatusCode::BAD_REQUEST, bind_refusal(listen, at, &e).into()))?)
    };
    // Both bound before anything is changed: a share address that cannot be bound changes nothing.
    let before_share = app.share();
    let share_listener = match &share {
        Some(Some(new)) if before_share.as_ref().is_none_or(|old| old.setting.listen != new.listen) => {
            let bound = tokio::net::TcpListener::bind(new.listen).await;
            Some(bound.map_err(|e| Failure(StatusCode::BAD_REQUEST, bind_refusal(new.listen, at, &e).into()))?)
        }
        _ => None,
    };
    let share_move = share.map(|new| {
        let swapped = share_listener.is_some();
        let after = new.map(|new| {
            let bound = share_listener
                .as_ref()
                .and_then(|l| l.local_addr().ok())
                .unwrap_or(new.listen);
            Arc::new(Reach::new(new, bound, Sources::all(Source::Saved)))
        });
        ShareMove {
            before: before_share,
            after,
            swapped,
        }
    });
    let keep = app.listeners.keep;
    let mut answer = serde_json::json!({
        "origin": origin,
        "listen": listen.to_string(),
        "origins": after.setting.origin_texts(),
        "trust_proxy": after.setting.trust_proxy.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "keep_within_s": keep.as_secs(),
    });
    if let Some(m) = &share_move {
        let after = m.after.as_ref();
        answer["share_listen"] = after.map(|r| r.setting.listen.to_string()).into();
        answer["share_origins"] = after.map(|r| r.setting.origin_texts()).unwrap_or_default().into();
    }
    listened.changes += 1;
    let id = listened.changes;
    let ends = tokio::time::Instant::now() + keep;
    // What the server answers to first: the first request on a new port
    // must find its name among them.
    let mut trying = Reach::trying(before, Arc::new(after), id, ends);
    if let Some(m) = share_move {
        app.put_share(m.meanwhile(id, ends));
        trying = trying.sharing(m);
    }
    app.reach.put(Arc::new(trying));
    if let Some(listener) = listener {
        listened.before = listened.serving.replace(Serving::start(app, listener));
    }
    if let Some(listener) = share_listener {
        listened.share_before = listened.share.replace(crate::serve::serve_share(app, listener));
    }
    let undoing = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep_until(ends).await;
        undo(&undoing, id).await;
    });
    eprintln!(
        "listening on {listen} as well, until the change is kept from there; it goes back in {} s if it is not",
        keep.as_secs()
    );
    Ok(answer)
}

/// The change `id`, not kept in time: answer to what the server answered to
/// before, and stop the listener it brought, whose connections are closed
/// once their exchanges end. Nothing was saved.
async fn undo(app: &Arc<App>, id: u64) {
    let mut listened = app.listeners.now.lock().await;
    let reach = app.reach();
    let Some(pending) = reach.pending.as_ref().filter(|p| p.id == id) else {
        return;
    };
    app.reach.put(pending.before.clone());
    if let Some(m) = &pending.share {
        app.put_share(m.before.clone());
        if m.swapped {
            let before = listened.share_before.take();
            if let Some(tried) = std::mem::replace(&mut listened.share, before) {
                tried.stop();
            }
        }
    }
    if let Some(before) = listened.before.take()
        && let Some(tried) = listened.serving.replace(before)
    {
        tried.stop();
    }
    eprintln!(
        "the change to {} was not kept in time: listening on {} again",
        pending.after.setting.listen, pending.before.setting.listen
    );
}

/// `POST /api/admin/listen/confirm` `{}`: keep the change that waits, from
/// a page at the new address. It is saved, the server answers to it alone,
/// and the listener from before is stopped: it takes no more connections,
/// and closes those it accepted once their exchanges end. 204; 409 when no
/// change waits, or when the request did not reach the server as the new
/// setting alone will (another address, or a name it will not answer to),
/// with where to keep it from.
pub(crate) async fn keep(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer { local, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let empty = serde_json::from_slice::<serde_json::Value>(&body)
        .map_err(|e| format!("the body is not JSON: {e}"))
        .and_then(|value| match value.as_object() {
            Some(object) => only_keys(object, &[]),
            None => Err("the body is not a JSON object".into()),
        });
    if let Err(message) = empty {
        return bad_request(message);
    }
    let text = |name| {
        headers
            .get(name)
            .and_then(|v: &axum::http::HeaderValue| v.to_str().ok())
            .map(str::to_owned)
    };
    let (host, origin) = (text(axum::http::header::HOST), text(axum::http::header::ORIGIN));
    // A task of its own, as a change.
    let kept = tokio::spawn(async move {
        let mut listened = app.listeners.now.lock().await;
        let reach = app.reach();
        let Some(pending) = &reach.pending else {
            let refused = "no change of where the server listens waits to be kept";
            return Err(Failure(StatusCode::CONFLICT, refused.into()));
        };
        if let Some(refused) = pending.refusal(local, host.as_deref(), origin.as_deref()) {
            return Err(Failure(StatusCode::CONFLICT, refused.into()));
        }
        // Saved first: a save that fails leaves the change to go back.
        let share = pending
            .share
            .as_ref()
            .map(|m| m.after.as_ref().map(|r| (r.setting.listen, r.setting.origin_texts())));
        save(&app, pending.after.setting.saved(), share).await?;
        if let Some(m) = &pending.share {
            app.put_share(m.after.clone());
            if let Some(before) = listened.share_before.take() {
                before.stop();
            }
            if m.after.is_none()
                && let Some(gone) = listened.share.take()
            {
                gone.stop();
            }
        }
        app.reach.put(pending.after.clone());
        if let Some(before) = listened.before.take() {
            before.stop();
        }
        eprintln!("listening on {} from now on", pending.after.setting.listen);
        Ok(())
    });
    match kept.await {
        Ok(Ok(())) => crate::login::no_content(None),
        Ok(Err(failure)) => failure.into_response(),
        Err(_) => Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()).into_response(),
    }
}

/// Save `saved` as the `[serve]` table of `config.toml`, on the writer, with
/// the share address `share` says (`None`: the one the file has stays).
async fn save(app: &Arc<App>, mut saved: ServeSettings, share: Option<Option<(SocketAddr, Vec<String>)>>) -> Result<(), Failure> {
    if let Some(share) = &share {
        (saved.share_listen, saved.share_origins) = match share {
            Some((at, names)) => (Some(*at), names.clone()),
            None => (None, Vec::new()),
        };
    }
    let keeps_share = share.is_none();
    let w = app.writer.clone();
    let done = tokio::task::spawn_blocking(move || {
        w.run(move |inst| {
            // Answered whatever happens, so that the writer goes on.
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if keeps_share && let Some(old) = inst.serve_settings()? {
                    // Not part of this change: what the file has, not what a flag gave this run.
                    (saved.share_listen, saved.share_origins) = (old.share_listen, old.share_origins);
                }
                inst.save_serve_settings(&saved)
            }))
            .unwrap_or_else(|_| Err(Error::Environment("the setting could not be saved".into())));
            Ok(done)
        })
    })
    .await;
    match done {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(Error::Rejected(message)))) => Err(Failure(StatusCode::BAD_REQUEST, message.into())),
        Ok(Ok(Err(e))) => {
            eprintln!("error: {e}");
            Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, e.to_string().into()))
        }
        // Only a writer that had stopped before.
        Ok(Err(e)) => Err(fail_stop(app, &e)),
        Err(_) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    }
}

/// Where a server listening on `addr` is reached from this computer:
/// a loopback address when it listens on one or on every address.
pub fn local_url(addr: SocketAddr) -> String {
    match addr.ip() {
        IpAddr::V4(ip) if ip.is_loopback() || ip.is_unspecified() => format!("http://127.0.0.1:{}", addr.port()),
        IpAddr::V6(ip) if ip.is_loopback() || ip.is_unspecified() => format!("http://[::1]:{}", addr.port()),
        _ => format!("http://{addr}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(listen: &str, origins: &[&str], accounts: bool, no_login: bool) -> Result<Listening, String> {
        let origins: Vec<String> = origins.iter().map(|o| o.to_string()).collect();
        Listening::check(listen.parse().unwrap(), &origins, Vec::new(), accounts, no_login)
    }

    #[test]
    fn a_setting_is_refused_for_what_the_command_line_has_always_refused() {
        assert!(check("127.0.0.1:8470", &[], false, true).is_ok(), "this computer only");
        assert!(check("0.0.0.0:8470", &["http://nas.local:8470"], true, false).is_ok());
        assert_eq!(
            check("0.0.0.0:8470", &[], true, false).unwrap_err(),
            "listening on 0.0.0.0:8470, an address other than this computer's, needs an origin (--origin): the name people will type to reach the server, e.g. http://nas.local:8470"
        );
        assert!(
            check("0.0.0.0:8470", &["http://nas.local:8470"], false, false)
                .unwrap_err()
                .contains("fotela account create")
        );
        let proxy = check("127.0.0.1:8470", &["https://photos.example"], true, true).unwrap_err();
        assert!(
            proxy.starts_with("--no-login"),
            "a proxy on this computer is reachable: {proxy}"
        );
        assert_eq!(
            check("0.0.0.0:8470", &["photos.example/path"], true, false).unwrap_err(),
            "photos.example/path is not an origin: write it as https://name or http://name:port"
        );
    }

    #[test]
    fn a_setting_is_saved_with_its_origins_as_a_browser_sends_them() {
        let saved = check("0.0.0.0:8470", &["HTTP://NAS.local:80/"], true, false).unwrap().saved();
        assert_eq!(saved.origins, vec!["http://nas.local".to_owned()]);
    }

    fn reach(listen: &str, origins: &[&str]) -> Reach {
        let origins: Vec<String> = origins.iter().map(|o| o.to_string()).collect();
        let setting = Listening::check(listen.parse().unwrap(), &origins, Vec::new(), true, false).unwrap();
        let bound = setting.listen;
        Reach::new(setting, bound, Sources::all(Source::Saved))
    }

    #[test]
    fn a_page_is_sent_only_where_the_new_setting_answers_and_a_port_change_that_leaves_it_nowhere_is_refused() {
        let nas = "http://nas.local:8470";
        /// A setting: where it listens, and its names.
        type Setting<'a> = (&'a str, &'a [&'a str]);
        let cases: [(&str, Setting, Setting, Result<&str, &str>); 9] = [
            // The port alone changed, the name forgotten: nowhere to go.
            (
                nas,
                ("0.0.0.0:8470", &[nas]),
                ("0.0.0.0:9000", &[nas]),
                Err(
                    "this page is at http://nas.local:8470, so on port 9000 it would be at http://nas.local:9000, which the setting does not name: add http://nas.local:9000 to the origins",
                ),
            ),
            (
                nas,
                ("0.0.0.0:8470", &[nas]),
                ("0.0.0.0:9000", &["https://photos.example", "http://nas.local:9000"]),
                Ok("http://nas.local:9000"),
            ),
            (
                "http://localhost:8470",
                ("127.0.0.1:8470", &[]),
                ("127.0.0.1:9000", &[]),
                Ok("http://localhost:9000"),
            ),
            // Loopback is not listened on any more: a name of the setting.
            (
                "http://127.0.0.1:8470",
                ("127.0.0.1:8470", &[]),
                ("192.168.1.5:9000", &["http://nas.local:9000"]),
                Ok("http://nas.local:9000"),
            ),
            (
                "http://127.0.0.1:8470",
                ("127.0.0.1:8470", &[]),
                ("0.0.0.0:8470", &[nas]),
                Ok("http://127.0.0.1:8470"),
            ),
            // Through a proxy, which keeps its name whatever the port behind it.
            (
                "https://photos.example",
                ("127.0.0.1:8470", &["https://photos.example"]),
                ("127.0.0.1:9000", &["https://photos.example"]),
                Ok("https://photos.example"),
            ),
            // Only the names changed: the first of them.
            (
                nas,
                ("0.0.0.0:8470", &[nas]),
                ("0.0.0.0:8470", &["http://photos.local:8470"]),
                Ok("http://photos.local:8470"),
            ),
            (
                "http://[::1]:8470",
                ("[::1]:8470", &[]),
                ("[::1]:9000", &[]),
                Ok("http://[::1]:9000"),
            ),
            (
                "http://127.0.0.1:8470",
                ("127.0.0.1:8470", &[]),
                ("127.0.0.1:8470", &[]),
                Ok("http://127.0.0.1:8470"),
            ),
        ];
        for (asked, before, after, expected) in cases {
            let (before, after) = (reach(before.0, before.1), reach(after.0, after.1));
            let found = destination(Some(asked), &before, &after);
            assert_eq!(found.as_deref(), expected.map_err(str::to_owned).as_deref(), "{asked}");
            if let Ok(went) = found {
                assert!(after.answers(&Origin::parse(&went).unwrap()), "{went} is not answered");
            }
        }
    }

    #[test]
    fn a_change_is_kept_only_by_a_request_that_reaches_the_server_as_the_new_setting_alone_will() {
        let before = Arc::new(reach("127.0.0.1:8470", &[]));
        let after = Arc::new(reach("0.0.0.0:9000", &["http://nas.local:9000"]));
        let ends = tokio::time::Instant::now() + Duration::from_secs(60);
        let trying = Reach::trying(before, after, 1, ends);
        for host in ["127.0.0.1:8470", "nas.local:9000", "127.0.0.1:9000"] {
            assert!(trying.hosts.iter().any(|h| h == host), "{host} is answered while it waits");
        }
        let pending = trying.pending.as_ref().unwrap();
        assert!((59..=60).contains(&pending.seconds_left()));
        let keeps =
            |local: &str, host: &str, origin: Option<&str>| pending.refusal(local.parse().unwrap(), Some(host), origin).is_none();
        assert!(keeps("192.168.1.5:9000", "nas.local:9000", Some("http://nas.local:9000")));
        assert!(keeps("127.0.0.1:9000", "127.0.0.1:9000", Some("http://127.0.0.1:9000")));
        assert!(
            keeps("[::ffff:192.168.1.5]:9000", "NAS.local:9000", None),
            "a read, which has no Origin"
        );
        assert!(
            !keeps("127.0.0.1:8470", "127.0.0.1:8470", Some("http://127.0.0.1:8470")),
            "the old address"
        );
        assert!(
            !keeps("127.0.0.1:8470", "127.0.0.1:9000", Some("http://127.0.0.1:9000")),
            "the new name at the old port"
        );
        assert!(
            !keeps("192.168.1.5:9000", "nas.local:9000", Some("http://127.0.0.1:8470")),
            "the old page"
        );
        assert!(!keeps("192.168.1.5:9000", "photos.example", None), "a name of neither");
        assert_eq!(
            pending
                .refusal("127.0.0.1:8470".parse().unwrap(), Some("127.0.0.1:8470"), None)
                .unwrap(),
            "keep this setting from a page that reaches the server where it now listens, 0.0.0.0:9000, by a name it answers to (http://127.0.0.1:9000, http://localhost:9000, http://[::1]:9000, http://nas.local:9000); this one came to 127.0.0.1:8470"
        );
        let one = Arc::new(reach("192.168.1.5:9000", &["http://nas.local:9000"]));
        let trying = Reach::trying(Arc::new(reach("127.0.0.1:8470", &[])), one, 2, ends);
        let pending = trying.pending.as_ref().unwrap();
        assert!(
            pending
                .refusal("192.168.1.6:9000".parse().unwrap(), Some("nas.local:9000"), None)
                .is_some(),
            "another address of this computer"
        );
    }

    #[test]
    fn this_computer_reaches_a_server_on_every_address_through_loopback() {
        for (addr, url) in [
            ("127.0.0.1:8470", "http://127.0.0.1:8470"),
            ("0.0.0.0:8470", "http://127.0.0.1:8470"),
            ("[::1]:8470", "http://[::1]:8470"),
            ("[::]:8470", "http://[::1]:8470"),
            ("192.168.1.5:8470", "http://192.168.1.5:8470"),
        ] {
            assert_eq!(local_url(addr.parse().unwrap()), url, "{addr}");
        }
    }
}

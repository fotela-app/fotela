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
        }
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
/// bound: the names it is reached by, the page it takes changes from, the
/// proxies it believes and the session cookie's name. Replaced whole when the
/// setting changes ([`ReachCell::replace`]); a request reads it once.
pub(crate) struct Reach {
    /// The setting, `listen` with the port actually bound.
    pub(crate) setting: Listening,
    pub(crate) from: Sources,
    /// The `Host` values this server answers to.
    pub(crate) hosts: Vec<String>,
    /// The `Origin` values a change is taken from: this server's own page.
    pub(crate) origins: Vec<String>,
    /// What a request for a `Host` this server does not answer to is told.
    pub(crate) host_refusal: &'static str,
    /// The session cookie's name. It follows the port, so that two servers on
    /// one machine do not share sessions: a session survives a change of the
    /// setting but not of the port.
    pub(crate) cookie_name: String,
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
            setting,
            from,
            hosts,
            origins,
            host_refusal,
            cookie_name: format!("fotela_session_{port}"),
        }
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

    pub(crate) fn replace(&self, reach: Reach) {
        *self.0.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = Arc::new(reach);
    }
}

/// The listener the server takes connections on. Its lock is held for the
/// whole of a change, so changes are made one at a time.
#[derive(Default)]
pub(crate) struct Listeners(tokio::sync::Mutex<Option<Serving>>);

impl Listeners {
    /// The first listener, served from the start.
    pub(crate) async fn begin(&self, serving: Serving) {
        *self.0.lock().await = Some(serving);
    }
}

/// Where a page that is at `asked` goes once the server answers to `reach`:
/// where it is, when the server is still reached by that name; through
/// loopback, when it came that way and the server still listens there;
/// else the first name the server is reached by, or this computer.
fn destination(asked: Option<&str>, reach: &Reach) -> String {
    let listen = reach.setting.listen;
    let takes_loopback = listen.ip().is_loopback() || listen.ip().is_unspecified();
    let asked = asked.and_then(|text| Origin::parse(text).ok());
    if let Some(asked) = &asked {
        let named = reach.setting.origins.iter().any(|o| o.text == asked.text);
        if named || (asked.loopback && takes_loopback && reach.origins.contains(&asked.text)) {
            return asked.text.clone();
        }
    }
    match reach.setting.origins.first() {
        Some(first) if !asked.as_ref().is_some_and(|a| a.loopback && takes_loopback) => first.text.clone(),
        _ => local_url(listen),
    }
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

/// `POST /api/admin/listen` `{"listen", "origins", "trust_proxy", "password"}`:
/// listen elsewhere, from now on and at every start, as `fotela listen set`
/// saves it. The new address is bound while the old one still serves; then
/// the setting is saved, the server answers to it, and the new listener
/// takes the place of the old. A setting given on the command line is not
/// changed here (409). 200 `{"origin", "listen", "origins", "trust_proxy"}`:
/// `origin` is where the page goes now. A session lasts unless the port
/// changed: the cookie's name follows it.
pub(crate) async fn change(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(Peer { addr: peer, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (listen, origins, trust_proxy, password) = match parse_change(&body) {
        Ok(asked) => asked,
        Err(message) => return bad_request(message),
    };
    if let Some(flag) = app.reach().from.flag() {
        let refused = format!(
            "the server was started with {flag}, so where it listens is the command line's for this run; start it without --port, --listen, --origin and --trust-proxy to change it here"
        );
        return Failure(StatusCode::CONFLICT, refused.into()).into_response();
    }
    let accounts = !app.auth.accounts().accounts.is_empty();
    let setting = match Listening::check(listen, &origins, trust_proxy, accounts, app.auth.no_login()) {
        Ok(setting) => setting,
        Err(message) => return bad_request(message),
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
    // A task of its own: a client that goes away leaves no setting saved
    // that the server does not answer to.
    let moved = tokio::spawn(async move {
        let _hold = hold;
        // Changes do not keep one another out at the desk; two moves would
        // leave the setting saved, the names answered and the listener of
        // different ones.
        let mut serving = app.listeners.0.lock().await;
        move_to(&app, &mut serving, setting, asked.as_deref()).await
    });
    match moved.await {
        Ok(Ok(answer)) => ([(axum::http::header::CACHE_CONTROL, "no-store")], Json(answer)).into_response(),
        Ok(Err(failure)) => failure.into_response(),
        Err(_) => Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()).into_response(),
    }
}

fn parse_change(body: &[u8]) -> Result<(SocketAddr, Vec<String>, Vec<IpAddr>, String), String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    only_keys(object, &["listen", "origins", "trust_proxy", "password"])?;
    let text = |name: &str| match object.get(name) {
        Some(serde_json::Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(format!("\"{name}\" is not a string")),
        None => Err(format!("\"{name}\" is missing")),
    };
    let texts = |name: &str| -> Result<Vec<String>, String> {
        let not = || format!("\"{name}\" is not a list of strings");
        let items = object.get(name).ok_or_else(|| format!("\"{name}\" is missing"))?;
        let items = items.as_array().ok_or_else(not)?;
        items.iter().map(|i| i.as_str().map(str::to_owned).ok_or_else(not)).collect()
    };
    let listen = text("listen")?;
    let listen = listen
        .parse()
        .map_err(|_| format!("{listen:?} is not an address and port, e.g. 0.0.0.0:8470"))?;
    let trust_proxy = (texts("trust_proxy")?.iter())
        .map(|p| p.parse().map_err(|_| format!("{p:?} is not an address")))
        .collect::<Result<_, _>>()?;
    Ok((listen, texts("origins")?, trust_proxy, text("password")?))
}

/// Bind, save, answer to the setting, serve the new listener and stop the
/// old one (`serving`), whose connections are closed once their exchanges
/// end; on a failure before the last three, nothing has changed.
async fn move_to(
    app: &Arc<App>,
    serving: &mut Option<Serving>,
    setting: Listening,
    asked: Option<&str>,
) -> Result<serde_json::Value, Failure> {
    let at = app.reach().setting.listen;
    let listener = if setting.listen == at {
        None
    } else {
        let bound = tokio::net::TcpListener::bind(setting.listen).await;
        Some(bound.map_err(|e| Failure(StatusCode::BAD_REQUEST, bind_refusal(setting.listen, at, &e).into()))?)
    };
    let bound = match &listener {
        Some(listener) => listener
            .local_addr()
            .map_err(|e| Failure(StatusCode::INTERNAL_SERVER_ERROR, e.to_string().into()))?,
        None => at,
    };
    let saved = setting.saved();
    let w = app.writer.clone();
    let done = tokio::task::spawn_blocking(move || {
        w.run(move |inst| {
            // Answered whatever happens, so that the writer goes on.
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inst.save_serve_settings(&saved)))
                .unwrap_or_else(|_| Err(Error::Environment("the setting could not be saved".into())));
            Ok(done)
        })
    })
    .await;
    match done {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(Error::Rejected(message)))) => return Err(Failure(StatusCode::BAD_REQUEST, message.into())),
        Ok(Ok(Err(e))) => {
            eprintln!("error: {e}");
            return Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, e.to_string().into()));
        }
        // Only a writer that had stopped before.
        Ok(Err(e)) => return Err(fail_stop(app, &e)),
        Err(_) => return Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    }
    let reach = Reach::new(setting, bound, Sources::all(Source::Saved));
    let answer = serde_json::json!({
        "origin": destination(asked, &reach),
        "listen": bound.to_string(),
        "origins": reach.setting.origin_texts(),
        "trust_proxy": reach.setting.trust_proxy.iter().map(ToString::to_string).collect::<Vec<_>>(),
    });
    // What the server answers to first: the first request on a new port
    // must find its name among them.
    app.reach.replace(reach);
    if let Some(listener) = listener
        && let Some(old) = serving.replace(Serving::start(app, listener))
    {
        // The connection that carries this answer is the old one's: it is
        // closed once the answer is written.
        old.stop();
    }
    eprintln!("listening on {bound} from now on");
    Ok(answer)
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

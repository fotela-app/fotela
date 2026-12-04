//! Where `serve` listens and who may reach it (design §28; OpenSpec
//! `admin-console`, U3 and D8).
//!
//! A setting comes from the command line (`--port`, `--listen`, `--origin`,
//! `--trust-proxy`), or, when none of those is given, from the `[serve]`
//! table of `config.toml` (`fotela listen set`, or an administrator on the
//! page), or is the default, 127.0.0.1:8470. Whatever its source, it is
//! checked by [`Listening::check`] alone, so the page and `fotela listen set`
//! refuse what the command line refuses.

use crate::origin::Origin;
use fotela_core::ServeSettings;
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

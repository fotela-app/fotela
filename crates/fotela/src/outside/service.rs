//! The sign-in service of `[sign_in]` in `config.toml`, and whether a token is its own: a signed
//! OpenID Connect ID token or logout token (a JWT) checked with the keys written there. Nothing is
//! ever fetched.
//!
//! The key says which algorithm it is for. A token that names another is refused, so neither `none`
//! nor a signature made with the public key as a shared secret is ever looked at.
//!
//! Both kinds go through [`Service::signed`] and [`Service::for_us`]; what each must say besides is
//! its own, and neither passes for the other.

use crate::origin::Origin;
use base64ct::{Base64UrlUnpadded, Encoding};
use fotela_core::SignInSettings;
use fotela_core::accounts::check_name;
use fotela_protocol::Timestamp;
use ring::signature::{self, RsaPublicKeyComponents, UnparsedPublicKey};
use serde::Deserialize;
use serde_json::{Map, Value};

/// A token must be shorter than this.
const TOKEN_MAX: usize = 8 * 1024;
/// How far the service's clock may be from this one, in seconds.
const LEEWAY_S: f64 = 60.0;
/// The oldest an answer may be, in seconds.
const ISSUED_MAX_S: f64 = 600.0;
/// How long ago the person may have proved who they are, when they were asked to do it again.
const FRESH_S: f64 = 300.0;
/// The fewest and the most bits of an RSA key.
const RSA_BITS: std::ops::RangeInclusive<usize> = 2048..=8192;
/// The members of a JWK that only a private or a shared key has.
const PRIVATE: [&str; 8] = ["d", "p", "q", "dp", "dq", "qi", "oth", "k"];
/// The member of `events` that says a token is one that ends sessions (Back-Channel Logout 1.0).
const LOGOUT_EVENT: &str = "http://schemas.openid.net/event/backchannel-logout";
/// The member that asks for the account's phones to go with its sessions. Ours: the standard has
/// no such thing, and a service that does not know it ends sessions alone.
const DEVICES_EVENT: &str = "https://fotela.app/events/end-devices";

/// A moment on the service's clock, in milliseconds: what its tokens say (`iat`, `toe`). It is
/// never compared with this server's own clock, which may be a minute away from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, Deserialize)]
pub(crate) struct ServiceTime(i64);

impl ServiceTime {
    /// A time of the standard (seconds since the epoch, perhaps with a fraction) in milliseconds,
    /// so that two of them an instant apart stay apart.
    pub(crate) fn of(seconds: f64) -> Self {
        ServiceTime((seconds * 1000.0).clamp(i64::MIN as f64, i64::MAX as f64) as i64)
    }

    /// The same moment on this server's clock, with the leeway between the two: the service's is
    /// within [`LEEWAY_S`] of this one, so nothing made before this can be newer than the event.
    pub(crate) fn with_leeway(self) -> Timestamp {
        let ms = self.0.saturating_add((LEEWAY_S * 1000.0) as i64);
        Timestamp::from_unix_seconds(ms.div_euclid(1000))
    }
}

/// A public key, as the check of a signature takes it.
enum Public {
    Rsa {
        n: Vec<u8>,
        e: Vec<u8>,
    },
    /// `0x04`, x, y.
    P256(Vec<u8>),
    Ed25519(Vec<u8>),
}

impl Public {
    /// The one algorithm this key is for, as a token names it.
    fn alg(&self) -> &'static str {
        match self {
            Public::Rsa { .. } => "RS256",
            Public::P256(_) => "ES256",
            Public::Ed25519(_) => "EdDSA",
        }
    }

    fn signed(&self, message: &[u8], signature: &[u8]) -> bool {
        match self {
            Public::Rsa { n, e } => RsaPublicKeyComponents { n, e }
                .verify(&signature::RSA_PKCS1_2048_8192_SHA256, message, signature)
                .is_ok(),
            Public::P256(point) => UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, point)
                .verify(message, signature)
                .is_ok(),
            Public::Ed25519(key) => UnparsedPublicKey::new(&signature::ED25519, key)
                .verify(message, signature)
                .is_ok(),
        }
    }
}

struct Key {
    kid: Option<String>,
    public: Public,
}

/// The service, as `serve` read it at start.
pub(crate) struct Service {
    /// What the page calls it.
    pub(crate) name: String,
    issuer: String,
    authorize: String,
    client_id: Option<String>,
    keys: Vec<Key>,
}

/// What an answer has to say to be the one that was asked for.
pub(crate) struct Expected<'a> {
    pub(crate) client_id: &'a str,
    /// The [`crate::outside::key_of`] of the nonce sent.
    pub(crate) nonce: &'a [u8; 32],
    /// The person had to prove again who they are.
    pub(crate) fresh: bool,
}

/// Why an answer was not taken. For the server's own log, in words that hold nothing of the answer; the
/// browser is told only that it was not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wrong {
    NoToken,
    /// A message that ends sessions without its `logout_token`, or one that is no form at all.
    NoMessage,
    TooLong,
    NotAToken,
    Algorithm,
    Signature,
    Claims,
    /// A message that ends sessions lacking what it must say.
    MessageClaims,
    Issuer,
    Audience,
    Nonce,
    /// A `nonce` in a message that ends sessions: an id token is not one of those.
    NonceHere,
    /// Its `events` do not say that it ends sessions: a token for something else.
    NotAnEnding,
    /// It says the event happened later than the message was made.
    Happened,
    Expired,
    Issued,
    NotFresh,
    /// No account that can be used is tied to the id it names.
    Nobody,
    /// Asked to prove it again, somebody else did, or the session that asked is gone.
    SomebodyElse,
    /// The service said that this person's sessions end, after the answer was made.
    SinceEnded,
}

impl std::fmt::Display for Wrong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Wrong::NoToken => "it has no id_token",
            Wrong::NoMessage => "it has no logout_token",
            Wrong::TooLong => "its token is 8 KiB or longer",
            Wrong::NotAToken => "its token is not a signed one of three parts",
            Wrong::Algorithm => "no key in jwks is for the algorithm (alg) and key id (kid) its token names",
            Wrong::Signature => "no key in jwks made its signature",
            Wrong::Claims => "its token lacks iss, sub, aud, exp, iat or nonce, or one of them is not what it should be",
            Wrong::MessageClaims => {
                "its token lacks iss, sub, aud, exp, iat, jti or events, or one of them is not what it should be"
            }
            Wrong::Issuer => "it is from another issuer than the one set",
            Wrong::Audience => "it is for another client than this server, or for others too",
            Wrong::Nonce => "it answers another question than the one asked (nonce)",
            Wrong::NonceHere => "its token has a nonce, which no message that ends sessions has: an id token is not one",
            Wrong::NotAnEnding => "its token does not say that it ends sessions (events)",
            Wrong::Happened => "it says the event happened later than the token was made (toe, iat)",
            Wrong::Expired => "it has expired (exp), or is not valid yet; compare the clocks",
            Wrong::Issued => "it was made more than 10 minutes ago, or later than now (iat); compare the clocks",
            Wrong::NotFresh => "the person was to sign in again, and it does not say they did in the last 5 minutes (auth_time)",
            Wrong::Nobody => "no account that can log in is tied to the id it names",
            Wrong::SomebodyElse => "the person was to sign in again, and it names somebody else, or their session has ended",
            Wrong::SinceEnded => "it was made before the service said that this person's sessions end: they sign in there again",
        })
    }
}

#[derive(Deserialize)]
struct Header {
    alg: String,
    kid: Option<String>,
    /// What a reader must understand to take the token: nothing here is understood.
    crit: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

/// A name that is there twice is an error: which one counts would depend on who reads them.
#[derive(Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    aud: Audience,
    azp: Option<String>,
    nonce: String,
    exp: f64,
    iat: f64,
    nbf: Option<f64>,
    auth_time: Option<f64>,
}

/// Whether a claim is there at all, whatever its value. An `Option` would read a `null` as nothing,
/// and a `nonce` of any kind makes a token no message that ends sessions.
#[derive(Default)]
struct There(bool);

impl<'de> Deserialize<'de> for There {
    fn deserialize<D: serde::Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(reader).map(|_| There(true))
    }
}

/// What a message that ends sessions says (Back-Channel Logout 1.0 §2.4). A name that is there
/// twice is an error, as in [`Claims`]; a name this version does not know is passed over.
#[derive(Deserialize)]
struct Logout {
    iss: String,
    sub: String,
    aud: Audience,
    azp: Option<String>,
    exp: f64,
    iat: f64,
    /// When the event happened (RFC 8417 §2.2); without it, `iat` is.
    toe: Option<f64>,
    /// It must be there, and nothing more is done with it: the time comparison already makes a
    /// message that comes twice end nothing it did not end the first time.
    #[serde(default)]
    jti: There,
    /// The standard forbids it, so that a message cannot be taken for an answer.
    #[serde(default)]
    nonce: There,
    events: Map<String, Value>,
}

/// What a message that ends sessions asks for.
pub(crate) struct Ending {
    /// The id at the service whose sessions end (`sub`).
    pub(crate) id: String,
    /// When it happened, on the service's clock.
    pub(crate) at: ServiceTime,
    /// It asks for the account's phones too.
    pub(crate) devices: bool,
}

/// Whether `events` has that member with an object for its value, as every member of a security
/// event token has (RFC 8417 §2.2). Anything else is a member this version does not understand.
fn event(events: &Map<String, Value>, name: &str) -> bool {
    events.get(name).is_some_and(Value::is_object)
}

/// `exp`, `nbf` and `iat` against this server's clock, with the leeway. Both an answer and a
/// message that ends sessions are held to it.
fn in_time(exp: f64, nbf: Option<f64>, iat: f64, now_ms: u64) -> Result<(), Wrong> {
    let now = now_ms as f64 / 1000.0;
    if exp + LEEWAY_S <= now || nbf.is_some_and(|from| from > now + LEEWAY_S) {
        return Err(Wrong::Expired);
    }
    if iat < now - ISSUED_MAX_S - LEEWAY_S || iat > now + LEEWAY_S {
        return Err(Wrong::Issued);
    }
    Ok(())
}

impl Service {
    /// `settings` checked. `Err`: what is wrong with them, in a sentence that holds nothing of a key.
    pub(crate) fn new(settings: SignInSettings) -> Result<Self, String> {
        check_name(&settings.name).map_err(|_| "name is not 1 to 64 characters that can be shown")?;
        for (key, address) in [("issuer", &settings.issuer), ("authorize", &settings.authorize)] {
            check_address(address).map_err(|why| format!("{key} {why}"))?;
        }
        if settings.issuer.contains('?') {
            return Err("issuer has a question mark, which the issuer of an OpenID Connect service never has".into());
        }
        if let Some(id) = &settings.client_id
            && !((1..=255).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic()))
        {
            return Err("client_id is not 1 to 255 visible ASCII characters".into());
        }
        Ok(Service {
            keys: keys_of(&settings.jwks)?,
            name: settings.name,
            issuer: settings.issuer,
            authorize: settings.authorize,
            client_id: settings.client_id,
        })
    }

    /// What the service knows this server as, reached at `origin`.
    pub(crate) fn client_id<'a>(&'a self, origin: &'a str) -> &'a str {
        self.client_id.as_deref().unwrap_or(origin)
    }

    /// Where a browser is sent, with `parameters` in the query.
    pub(crate) fn question(&self, parameters: &[(&str, &str)]) -> String {
        let mut address = self.authorize.clone();
        let mut join = if address.contains('?') { '&' } else { '?' };
        for (name, value) in parameters {
            address.push(join);
            address.push_str(name);
            address.push('=');
            encode(value, &mut address);
            join = '&';
        }
        address
    }

    /// Whether `token` is this service's answer to what was asked, at `now_ms`: the id it names
    /// (`sub`), and when it was made on the service's clock, which the session it opens remembers.
    pub(crate) fn check(&self, token: &str, expected: &Expected, now_ms: u64) -> Result<(String, ServiceTime), Wrong> {
        let said: Claims = serde_json::from_slice(&self.signed(token)?).map_err(|_| Wrong::Claims)?;
        self.for_us(&said.iss, &said.aud, said.azp.as_deref(), expected.client_id)?;
        if &super::key_of(&said.nonce) != expected.nonce {
            return Err(Wrong::Nonce);
        }
        in_time(said.exp, said.nbf, said.iat, now_ms)?;
        let now = now_ms as f64 / 1000.0;
        let fresh = |at: f64| at >= now - FRESH_S && at <= now + LEEWAY_S;
        if expected.fresh && !said.auth_time.is_some_and(fresh) {
            return Err(Wrong::NotFresh);
        }
        Ok((said.sub, ServiceTime::of(said.iat)))
    }

    /// Whether `token` is this service's message that a person's sessions end, at `now_ms`, sent to
    /// a server it knows as `client_id`: who it is about, when it happened, and what else it asks
    /// for. An answer is no such message: it has a `nonce` and no `events`.
    pub(crate) fn ending(&self, token: &str, client_id: &str, now_ms: u64) -> Result<Ending, Wrong> {
        let said: Logout = serde_json::from_slice(&self.signed(token)?).map_err(|_| Wrong::MessageClaims)?;
        self.for_us(&said.iss, &said.aud, said.azp.as_deref(), client_id)?;
        if !said.jti.0 {
            return Err(Wrong::MessageClaims);
        }
        if said.nonce.0 {
            return Err(Wrong::NonceHere);
        }
        if !event(&said.events, LOGOUT_EVENT) {
            return Err(Wrong::NotAnEnding);
        }
        // A `nbf` is not read: the standard names iss, aud, iat and exp, and the rest is passed over.
        in_time(said.exp, None, said.iat, now_ms)?;
        // An old one is fine: a service may try again for days, each time with a new token.
        if said.toe.is_some_and(|toe| toe > said.iat + LEEWAY_S) {
            return Err(Wrong::Happened);
        }
        Ok(Ending {
            id: said.sub,
            at: ServiceTime::of(said.toe.unwrap_or(said.iat)),
            devices: event(&said.events, DEVICES_EVENT),
        })
    }

    /// The claims of `token`, once its signature is found to be the service's. Nothing it says is
    /// read before that, save which key to try.
    fn signed(&self, token: &str) -> Result<Vec<u8>, Wrong> {
        if token.len() >= TOKEN_MAX {
            return Err(Wrong::TooLong);
        }
        let mut parts = token.split('.');
        let (Some(header), Some(claims), Some(signature), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
            return Err(Wrong::NotAToken);
        };
        let read = |part: &str| Base64UrlUnpadded::decode_vec(part).map_err(|_| Wrong::NotAToken);
        let named: Header = serde_json::from_slice(&read(header)?).map_err(|_| Wrong::NotAToken)?;
        if named.crit.is_some() {
            return Err(Wrong::NotAToken);
        }
        let signature = read(signature)?;
        let message = &token.as_bytes()[..header.len() + 1 + claims.len()];
        let mut fits = (self.keys.iter())
            .filter(|key| key.public.alg() == named.alg)
            .filter(|key| match (&named.kid, &key.kid) {
                (Some(named), Some(kid)) => named == kid,
                _ => true,
            })
            .peekable();
        if fits.peek().is_none() {
            return Err(Wrong::Algorithm);
        }
        if !fits.any(|key| key.public.signed(message, &signature)) {
            return Err(Wrong::Signature);
        }
        read(claims)
    }

    /// Whether a token the service signed was made for this server, reached as `client_id`.
    fn for_us(&self, iss: &str, aud: &Audience, azp: Option<&str>, client_id: &str) -> Result<(), Wrong> {
        if iss != self.issuer {
            return Err(Wrong::Issuer);
        }
        let for_us = match aud {
            Audience::One(one) => one == client_id,
            Audience::Many(many) => matches!(many.as_slice(), [one] if one == client_id),
        };
        if !for_us || azp.is_some_and(|azp| azp != client_id) {
            return Err(Wrong::Audience);
        }
        Ok(())
    }
}

/// `text` as a value in a query: everything but the unreserved characters of RFC 3986 is escaped.
fn encode(text: &str, into: &mut String) {
    use std::fmt::Write;
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            into.push(byte as char);
        } else {
            let _ = write!(into, "%{byte:02X}");
        }
    }
}

/// An address of the service: https, or http on this computer; no user name, no fragment.
fn check_address(address: &str) -> Result<(), &'static str> {
    let wrong = "is not an address like https://id.example/authorize";
    if !address.bytes().all(|b| b.is_ascii_graphic()) || address.contains(['#', '\\']) || address.len() > 2048 {
        return Err(wrong);
    }
    let (scheme, rest) = address.split_once("://").ok_or(wrong)?;
    let host = rest.split(['/', '?']).next().unwrap_or(rest);
    let origin = Origin::parse(&format!("{scheme}://{host}")).map_err(|_| wrong)?;
    if !origin.https && !origin.loopback {
        return Err("is not https: only a service on this computer (localhost) may be http");
    }
    Ok(())
}

/// The keys of a JWK set that sign tokens this version can check. One for something else (another
/// algorithm, encryption) is passed over, as a service's set may hold such; one that is private or
/// broken, or too weak, is an error, and so is a set with none that can be used.
fn keys_of(jwks: &str) -> Result<Vec<Key>, String> {
    // Neither error repeats what it read: it may be a private key.
    let set: Value = serde_json::from_str(jwks).map_err(|_| "jwks is not JSON")?;
    let entries = set.get("keys").and_then(Value::as_array);
    let entries = entries.ok_or("jwks is not a JWK set: {\"keys\": [...]}")?;
    let mut keys = Vec::new();
    for (n, entry) in entries.iter().enumerate() {
        let entry = entry
            .as_object()
            .ok_or_else(|| format!("jwks: key {} is not an object", n + 1))?;
        if PRIVATE.iter().any(|member| entry.contains_key(*member)) {
            return Err(format!(
                "jwks: key {} is a private or a shared key. Take it out of config.toml, count it as known to others, and put in the public one alone",
                n + 1
            ));
        }
        if let Some(key) = key_of_jwk(entry).map_err(|why| format!("jwks: key {} {why}", n + 1))? {
            keys.push(key);
        }
    }
    if keys.is_empty() {
        return Err("jwks has no key that can be used: RS256 with at least 2048 bits, ES256 or EdDSA (Ed25519)".into());
    }
    Ok(keys)
}

fn key_of_jwk(entry: &Map<String, Value>) -> Result<Option<Key>, String> {
    let text = |name: &str| match entry.get(name) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str())),
        Some(_) => Err(format!("has a {name} that is not a string")),
    };
    let bytes = |name: &str| -> Result<Vec<u8>, String> {
        let written = text(name)?.ok_or_else(|| format!("has no {name}"))?;
        Base64UrlUnpadded::decode_vec(written).map_err(|_| format!("has a {name} that is not base64url"))
    };
    let kid = text("kid")?.map(str::to_owned);
    let verifies = |ops: &Value| ops.as_array().is_some_and(|ops| ops.iter().any(|op| op == "verify"));
    if text("use")?.is_some_and(|usage| usage != "sig") || entry.get("key_ops").is_some_and(|ops| !verifies(ops)) {
        return Ok(None);
    }
    let alg = text("alg")?;
    let public = match (text("kty")?, text("crv")?) {
        (Some("RSA"), _) if alg.is_none_or(|a| a == "RS256") => {
            let trimmed = |mut number: Vec<u8>| {
                let zeros = number.iter().take_while(|b| **b == 0).count();
                number.drain(..zeros);
                number
            };
            let (n, e) = (trimmed(bytes("n")?), trimmed(bytes("e")?));
            let bits = n.first().map_or(0, |first| n.len() * 8 - first.leading_zeros() as usize);
            if !RSA_BITS.contains(&bits) {
                return Err(format!(
                    "is an RSA key of {bits} bits: it must have at least {}, and at most {}",
                    RSA_BITS.start(),
                    RSA_BITS.end()
                ));
            }
            if e.is_empty() {
                return Err("has no e".into());
            }
            Public::Rsa { n, e }
        }
        (Some("EC"), Some("P-256")) if alg.is_none_or(|a| a == "ES256") => {
            let (x, y) = (bytes("x")?, bytes("y")?);
            if (x.len(), y.len()) != (32, 32) {
                return Err("is a P-256 key whose x and y are not 32 bytes each".into());
            }
            Public::P256([&[4], x.as_slice(), y.as_slice()].concat())
        }
        (Some("OKP"), Some("Ed25519")) if alg.is_none_or(|a| a == "EdDSA") => {
            let x = bytes("x")?;
            if x.len() != 32 {
                return Err("is an Ed25519 key whose x is not 32 bytes".into());
            }
            Public::Ed25519(x)
        }
        (None, _) => return Err("has no kty".into()),
        _ => return Ok(None),
    };
    Ok(Some(Key { kid, public }))
}

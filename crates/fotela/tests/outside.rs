//! Outside sign-in (`[sign_in]` in `config.toml`, `docs/architecture/outside-sign-in.md`), asked of the
//! real binary. The sign-in service is made here and signs with keys of its own; the browser is a list
//! of cookies.

use crate::common;

use base64ct::{Base64UrlUnpadded, Encoding};
use common::*;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, Ed25519KeyPair, KeyPair, RSA_PKCS1_SHA256, RsaKeyPair};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse";
const ID: &str = "user-0001";
const ISSUER: &str = "https://id.example";
/// Nobody waits after a refused answer, except where a test says so.
const QUIET: &str =
    "durable=0,password_memory_kib=64,password_passes=1,login_delay_after=1000,login_lock_after=1000,sign_in_wait_ms=300";
/// Made for these tests with `openssl genpkey` and used nowhere else: ring signs with an RSA key, and
/// makes none.
const RSA_KEY: &[u8] = include_bytes!("fixtures/sign-in/test-only-rsa-2048.pk8");
/// The member of `events` that says a person's sessions end, and ours that asks for the phones too.
const LOGOUT_EVENT: &str = "http://schemas.openid.net/event/backchannel-logout";
const DEVICES_EVENT: &str = "https://fotela.app/events/end-devices";

fn b64(bytes: &[u8]) -> String {
    Base64UrlUnpadded::encode_string(bytes)
}

fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_secs() as i64
}

#[track_caller]
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

enum Signer {
    Rsa(Box<RsaKeyPair>),
    P256(EcdsaKeyPair),
    Ed25519(Ed25519KeyPair),
}

impl Signer {
    fn rsa() -> Self {
        Signer::Rsa(Box::new(RsaKeyPair::from_pkcs8(RSA_KEY).unwrap()))
    }
    fn p256() -> Self {
        let (rng, kind) = (SystemRandom::new(), &ECDSA_P256_SHA256_FIXED_SIGNING);
        let key = EcdsaKeyPair::generate_pkcs8(kind, &rng).unwrap();
        Signer::P256(EcdsaKeyPair::from_pkcs8(kind, key.as_ref(), &rng).unwrap())
    }
    fn ed25519() -> Self {
        let key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        Signer::Ed25519(Ed25519KeyPair::from_pkcs8(key.as_ref()).unwrap())
    }
    fn alg(&self) -> &'static str {
        match self {
            Signer::Rsa(_) => "RS256",
            Signer::P256(_) => "ES256",
            Signer::Ed25519(_) => "EdDSA",
        }
    }
    fn jwk(&self, kid: &str) -> Value {
        match self {
            Signer::Rsa(key) => {
                let public = ring::rsa::PublicKeyComponents::<Vec<u8>>::from(key.public());
                json!({ "kty": "RSA", "use": "sig", "alg": "RS256", "kid": kid, "n": b64(&public.n), "e": b64(&public.e) })
            }
            Signer::P256(key) => {
                let point = key.public_key().as_ref();
                json!({ "kty": "EC", "crv": "P-256", "kid": kid, "x": b64(&point[1..33]), "y": b64(&point[33..]) })
            }
            Signer::Ed25519(key) => {
                json!({ "kty": "OKP", "crv": "Ed25519", "kid": kid, "x": b64(key.public_key().as_ref()) })
            }
        }
    }
    fn sign(&self, message: &[u8]) -> Vec<u8> {
        let rng = SystemRandom::new();
        match self {
            Signer::Rsa(key) => {
                let mut signature = vec![0; key.public().modulus_len()];
                key.sign(&RSA_PKCS1_SHA256, &rng, message, &mut signature).unwrap();
                signature
            }
            Signer::P256(key) => key.sign(&rng, message).unwrap().as_ref().to_vec(),
            Signer::Ed25519(key) => key.sign(message).as_ref().to_vec(),
        }
    }
    fn token(&self, header: &Value, claims: &str) -> String {
        let signed = format!("{}.{}", b64(header.to_string().as_bytes()), b64(claims.as_bytes()));
        let signature = b64(&self.sign(signed.as_bytes()));
        format!("{signed}.{signature}")
    }
    /// As the service signs it: the header names the algorithm and the key.
    fn answers(&self, claims: &Value) -> String {
        self.token(&json!({ "alg": self.alg(), "kid": "k1", "typ": "JWT" }), &claims.to_string())
    }
    /// As the service signs a message that ends sessions. Its `typ` is the one the standard
    /// recommends; this server passes `typ` over, and takes the message by what it says.
    fn message(&self, claims: &Value) -> String {
        self.message_of(&claims.to_string())
    }
    /// The same, of claims written out by hand: a name can be there twice.
    fn message_of(&self, claims: &str) -> String {
        self.token(&json!({ "alg": self.alg(), "kid": "k1", "typ": "logout+jwt" }), claims)
    }
}

fn table(jwks: &Value, more: &str) -> String {
    format!(
        "[sign_in]\nname = \"Example sign-in\"\nissuer = \"{ISSUER}\"\nauthorize = \"https://id.example/authorize?tenant=7\"\njwks = '''{jwks}'''\n{more}"
    )
}

fn configure(cli: &Cli, text: &str) {
    std::fs::write(cli.data().join("config.toml"), text).unwrap();
}

fn create(cli: &Cli, args: &[&str]) {
    let mut all = vec!["account", "create"];
    all.extend_from_slice(args);
    cli.run_with_input(&all, &format!("{PASSWORD}\n")).ok();
}

/// A library whose administrator, Anna, is tied to [`ID`] at `signer`'s service.
fn tied(signer: &Signer) -> Cli {
    let cli = Cli::new();
    configure(&cli, &table(&json!({ "keys": [signer.jwk("k1")] }), ""));
    create(&cli, &["anna", "--admin", "--outside-id", ID]);
    cli
}

fn start_with(cli: &Cli, args: &[&str], tuning: &str) -> (Server, Captured) {
    Server::start_captured(cli, args, &[("FOTELA_DEBUG_TUNING", OsStr::new(tuning))])
}

fn start(cli: &Cli) -> Server {
    start_with(cli, &[], QUIET).0
}

/// What a browser keeps between two requests.
#[derive(Default, Clone)]
struct Browser(BTreeMap<String, String>);

/// What `/sign-in/start` sent the browser off with.
struct Question {
    address: String,
    asked: BTreeMap<String, String>,
    set_cookie: String,
}

fn unescaped(text: &str) -> String {
    let mut bytes = text.bytes();
    let mut out = Vec::new();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let digits = [bytes.next().unwrap(), bytes.next().unwrap()];
        out.push(u8::from_str_radix(std::str::from_utf8(&digits).unwrap(), 16).unwrap());
    }
    String::from_utf8(out).unwrap()
}

/// As a browser writes a field of a form: a token is all of characters it leaves alone.
fn escaped(text: &str) -> String {
    let written = |b: u8| match b {
        b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'-' | b'.' | b'_' => char::from(b).to_string(),
        _ => format!("%{b:02X}"),
    };
    text.bytes().map(written).collect()
}

impl Browser {
    fn header(&self) -> String {
        let pairs: Vec<String> = self.0.iter().map(|(name, value)| format!("{name}={value}")).collect();
        pairs.join("; ")
    }
    /// Keep what an answer sets, and drop what it takes back.
    fn keep(&mut self, reply: &Reply) {
        for (_, set) in reply.headers.iter().filter(|(name, _)| name == "set-cookie") {
            let (name, value) = set.split(';').next().unwrap().split_once('=').unwrap();
            if set.contains("Max-Age=0") {
                self.0.remove(name);
            } else {
                self.0.insert(name.to_owned(), value.to_owned());
            }
        }
    }
    fn get(&mut self, server: &Server, path: &str, host: &str) -> Reply {
        let cookies = self.header();
        let mut headers = vec![("Host", host)];
        if !cookies.is_empty() {
            headers.push(("Cookie", cookies.as_str()));
        }
        let reply = server.bare("GET", path, &headers, None);
        self.keep(&reply);
        reply
    }
    fn asks_at(&mut self, server: &Server, path: &str, host: &str) -> Question {
        let reply = self.get(server, path, host);
        assert_eq!(reply.status, 303, "{}", String::from_utf8_lossy(&reply.body));
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        let (address, query) = reply.header("location").unwrap().split_once('?').unwrap();
        Question {
            address: address.to_owned(),
            asked: (query.split('&'))
                .map(|pair| pair.split_once('=').unwrap())
                .map(|(name, value)| (name.to_owned(), unescaped(value)))
                .collect(),
            set_cookie: reply.header("set-cookie").unwrap_or_default().to_owned(),
        }
    }
    fn asks(&mut self, server: &Server, path: &str) -> Question {
        self.asks_at(server, path, &server.addr.clone())
    }
    /// The form the service's page has this browser send, as a browser sends it from another site.
    fn sends_at(&mut self, server: &Server, form: &[(&str, &str)], host: &str) -> Reply {
        let body: Vec<String> = form
            .iter()
            .map(|(name, value)| format!("{name}={}", escaped(value)))
            .collect();
        // The session's cookie is `SameSite=Strict`: it does not go with another site's form.
        let mut sent = self.clone();
        sent.0.retain(|name, _| !name.starts_with("fotela_session"));
        let cookies = sent.header();
        let mut headers = vec![
            ("Host", host),
            ("Origin", "https://id.example"),
            ("Sec-Fetch-Site", "cross-site"),
            ("Content-Type", "application/x-www-form-urlencoded"),
        ];
        if !cookies.is_empty() {
            headers.push(("Cookie", cookies.as_str()));
        }
        let reply = server.bare("POST", "/sign-in/back", &headers, Some(&body.join("&")));
        self.keep(&reply);
        reply
    }
    fn sends(&mut self, server: &Server, question: &Question, token: &str) -> Reply {
        let form = [("state", question.asked["state"].as_str()), ("id_token", token)];
        self.sends_at(server, &form, &server.addr.clone())
    }
    /// The whole way, for the person `id` names.
    fn signs_in(server: &Server, signer: &Signer, id: &str) -> Self {
        let mut browser = Browser::default();
        let question = browser.asks(server, "/sign-in/start");
        let reply = browser.sends(server, &question, &signer.answers(&question.claims(id)));
        assert_eq!(landed(&reply), "/");
        browser
    }
    fn session(&mut self, server: &Server) -> Value {
        self.get(server, "/api/v1/session", &server.addr.clone()).json()
    }
    fn is_signed_in(&mut self, server: &Server) -> bool {
        self.session(server).get("account").is_some()
    }
    fn posts(&self, server: &Server, path: &str, body: &Value) -> Reply {
        server.post(path, &body.to_string(), &[("Cookie", &self.header())])
    }
    /// Signs in again at the service, from the screen `to`.
    fn confirms(&mut self, server: &Server, signer: &Signer, id: &str, to: &str) -> Reply {
        let question = self.asks(server, &format!("/sign-in/start?again=1&to={to}"));
        let mut claims = question.claims(id);
        claims["auth_time"] = now().into();
        self.sends(server, &question, &signer.answers(&claims))
    }
}

impl Question {
    /// What a service that does all it should says of the person `id` names.
    fn claims(&self, id: &str) -> Value {
        json!({
            "iss": ISSUER, "sub": id, "aud": self.asked["client_id"], "nonce": self.asked["nonce"],
            "iat": now(), "exp": now() + 300,
        })
    }
}

/// What a service that does all it should says when the sessions of the person `id` names end.
fn ends(server: &Server, id: &str) -> Value {
    json!({
        "iss": ISSUER, "sub": id, "aud": format!("http://{}", server.addr),
        "iat": now(), "exp": now() + 300, "jti": "a-made-up-one",
        "events": { LOGOUT_EVENT: {} },
    })
}

/// The service's own server sends the form: no cookie, no `Origin` and no device token.
fn sends_ended(server: &Server, form: &[(&str, &str)]) -> Reply {
    let body: Vec<String> = (form.iter())
        .map(|(name, value)| format!("{name}={}", escaped(value)))
        .collect();
    let kind = [("Content-Type", "application/x-www-form-urlencoded")];
    server.bare("POST", "/sign-in/ended", &kind, Some(&body.join("&")))
}

fn says_ended(server: &Server, signer: &Signer, claims: &Value) -> Reply {
    sends_ended(server, &[("logout_token", &signer.message(claims))])
}

/// It was taken: nothing in the body, and no cache keeps the answer.
#[track_caller]
fn taken(reply: &Reply) {
    let body = String::from_utf8_lossy(&reply.body);
    assert_eq!(
        (reply.status, reply.header("cache-control")),
        (200, Some("no-store")),
        "{body}"
    );
    assert!(reply.body.is_empty(), "{body}");
}

/// It does not hold: 400, and no reason that tells a stranger which part was wrong.
#[track_caller]
fn not_held(reply: &Reply, what: &str) {
    let body = String::from_utf8_lossy(&reply.body);
    assert_eq!(
        (reply.status, reply.header("cache-control")),
        (400, Some("no-store")),
        "{what}: {body}"
    );
    assert!(reply.body.is_empty(), "{what}: {body}");
}

#[track_caller]
fn landed(reply: &Reply) -> &str {
    assert_eq!(reply.status, 303, "{}", String::from_utf8_lossy(&reply.body));
    reply.header("location").unwrap()
}

fn opens_a_session(reply: &Reply) -> bool {
    (reply.headers.iter()).any(|(name, value)| name == "set-cookie" && value.starts_with("fotela_session"))
}

#[track_caller]
fn refused(reply: &Reply, status: u16, code: &str, what: &str) {
    let body = String::from_utf8_lossy(&reply.body);
    assert_eq!(
        (reply.status, reply.header("fotela-code")),
        (status, Some(code)),
        "{what}: {body}"
    );
}

fn accounts_file(cli: &Cli) -> Value {
    serde_json::from_slice(&std::fs::read(cli.data().join("meta/system/accounts.json")).unwrap()).unwrap()
}

/// `config.toml`, with a socket for whoever runs the server beside the service.
#[cfg(unix)]
fn operated(cli: &Cli, signer: &Signer, look_only: bool) {
    let socket = cli.dir.path().join("op.sock");
    let jwks = json!({ "keys": [signer.jwk("k1")] });
    configure(
        cli,
        &table(
            &jwks,
            &format!("\n[operator]\nsocket = {socket:?}\nlook_only = {look_only}\n"),
        ),
    );
}

#[test]
fn an_answer_signed_with_each_of_the_three_algorithms_signs_the_person_in() {
    for signer in [Signer::rsa(), Signer::p256(), Signer::ed25519()] {
        let cli = tied(&signer);
        let server = start(&cli);
        let mut browser = Browser::default();
        assert_eq!(
            browser.session(&server),
            json!({ "setup": false, "no_login": false, "sign_in": { "name": "Example sign-in" } })
        );

        let question = browser.asks(&server, "/sign-in/start");
        assert_eq!(question.address, "https://id.example/authorize");
        let origin = format!("http://{}", server.addr);
        let port = server.addr.split(':').nth(1).unwrap();
        for (name, value) in [
            ("tenant", "7"),
            ("response_type", "id_token"),
            ("response_mode", "form_post"),
            ("scope", "openid"),
            ("client_id", &origin),
            ("redirect_uri", &format!("{origin}/sign-in/back")),
        ] {
            assert_eq!(question.asked[name], value, "{name}");
        }
        assert_eq!(question.asked.len(), 8, "{:?}", question.asked.keys());
        assert!(["state", "nonce"].iter().all(|name| question.asked[*name].len() == 64));
        let cookie: Vec<&str> = question.set_cookie.split("; ").collect();
        assert!(cookie[0].starts_with(&format!("fotela_sign_in_{port}=")), "{cookie:?}");
        assert_eq!(cookie[1..], ["HttpOnly", "Secure", "SameSite=None", "Path=/", "Max-Age=600"]);

        let reply = browser.sends(&server, &question, &signer.answers(&question.claims(ID)));
        assert_eq!(landed(&reply), "/", "{}", signer.alg());
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        let set: Vec<&str> = (reply.headers.iter())
            .filter(|(name, _)| name == "set-cookie")
            .map(|(_, value)| value.as_str())
            .collect();
        assert!(
            set[0].contains("; HttpOnly; SameSite=Strict; Path=/; Max-Age="),
            "as every login's: {}",
            set[0]
        );
        assert!(set[1].starts_with(&format!("fotela_sign_in_{port}=;")), "{}", set[1]);
        let account = &browser.session(&server)["account"];
        assert_eq!(
            (&account["login"], &account["outside"]),
            (&json!("anna"), &json!(true)),
            "{account}"
        );
        assert_eq!(browser.get(&server, "/api/v1/accounts", &server.addr).status, 200);
    }
}

#[test]
fn a_server_told_of_no_service_has_neither_address() {
    let cli = Cli::new();
    create(&cli, &["anna", "--admin"]);
    let server = start(&cli);
    let mut browser = Browser::default();
    assert_eq!(server.get("/sign-in/start").status, 404);
    let reply = browser.sends_at(&server, &[("state", "x"), ("id_token", "x")], &server.addr);
    assert_eq!(reply.status, 404);
    assert_eq!(browser.session(&server), json!({ "setup": false, "no_login": false }));
}

#[test]
fn at_an_https_name_the_cookies_are_for_https_and_for_that_name_alone() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    let (server, _) = start_with(
        &cli,
        &["--origin", "https://photos.example", "--origin", "http://nas.local"],
        QUIET,
    );
    let mut browser = Browser::default();
    let question = browser.asks_at(&server, "/sign-in/start", "photos.example");
    assert_eq!(question.asked["client_id"], "https://photos.example");
    assert_eq!(question.asked["redirect_uri"], "https://photos.example/sign-in/back");
    assert!(
        question.set_cookie.starts_with("__Host-fotela_sign_in_"),
        "{}",
        question.set_cookie
    );

    // A cookie another site under the same domain could have set does not do.
    let token = signer.answers(&question.claims(ID));
    let form = [("state", question.asked["state"].as_str()), ("id_token", token.as_str())];
    let mut tossed = Browser::default();
    for (name, value) in &browser.0 {
        tossed.0.insert(name.replace("__Host-", ""), value.clone());
    }
    assert_eq!(
        landed(&tossed.sends_at(&server, &form, "photos.example")),
        "/login#sign-in=stale"
    );

    let question = browser.asks_at(&server, "/sign-in/start", "photos.example");
    let token = signer.answers(&question.claims(ID));
    let form = [("state", question.asked["state"].as_str()), ("id_token", token.as_str())];
    let reply = browser.sends_at(&server, &form, "photos.example");
    assert_eq!(landed(&reply), "/");
    let session = reply.header("set-cookie").unwrap();
    assert!(
        session.starts_with("fotela_session_") && session.ends_with("; Secure"),
        "{session}"
    );

    // Without https the browser would not keep the cookie: it is said before the way there and back.
    let reply = Browser::default().get(&server, "/sign-in/start", "nas.local");
    assert_eq!(landed(&reply), "/login#sign-in=insecure");
    assert_eq!(reply.header("set-cookie"), None);
    assert_eq!(Browser::default().get(&server, "/sign-in/start", "evil.example").status, 403);
}

#[test]
fn a_client_id_that_is_set_is_the_one_asked_with_and_the_one_an_answer_must_be_for() {
    let signer = Signer::ed25519();
    let cli = tied(&signer);
    let jwks = json!({ "keys": [signer.jwk("k1")] });
    configure(
        &cli,
        &table(&jwks, "client_id = \"photos of anna\"\n").replace("photos of anna", "photos-7"),
    );
    let server = start(&cli);
    let mut browser = Browser::default();
    let question = browser.asks(&server, "/sign-in/start");
    assert_eq!(question.asked["client_id"], "photos-7");
    let mut claims = question.claims(ID);
    claims["aud"] = format!("http://{}", server.addr).into();
    assert_eq!(
        landed(&browser.sends(&server, &question, &signer.answers(&claims))),
        "/login#sign-in=refused"
    );
    assert!(Browser::signs_in(&server, &signer, ID).is_signed_in(&server));
}

/// `claims` with `name` set to `value`, or without it when that is null.
fn with(claims: &Value, name: &str, value: Value) -> Value {
    let mut claims = claims.clone();
    match value {
        Value::Null => {
            claims.as_object_mut().unwrap().remove(name);
        }
        value => claims[name] = value,
    }
    claims
}

#[test]
fn each_thing_an_answer_must_be_is_checked_alone_and_the_browser_is_told_the_same() {
    let (rsa, ec) = (Signer::rsa(), Signer::p256());
    let cli = tied(&ec);
    configure(&cli, &table(&json!({ "keys": [rsa.jwk("rsa"), ec.jwk("k1")] }), ""));
    create(&cli, &["ben"]);
    let (mut server, captured) = start_with(&cli, &[], QUIET);
    let us = format!("http://{}", server.addr);

    type Made<'a> = Box<dyn Fn(&Value) -> String + 'a>;
    let claim = |name: &'static str, value: Value| -> Made {
        let ec = &ec;
        Box::new(move |claims| ec.answers(&with(claims, name, value.clone())))
    };
    let header = |header: Value| -> Made {
        let ec = &ec;
        Box::new(move |claims| ec.token(&header, &claims.to_string()))
    };
    let at = |offset: i64| json!(now() + offset);

    // As good as the plain one: what a service may add, and clocks a little apart.
    let good: Vec<(&str, Made)> = vec![
        ("nothing changed", claim("extra", json!({ "email": "anna@example.com" }))),
        ("a list of one", claim("aud", json!([us]))),
        ("we are the party it was made for", claim("azp", json!(us))),
        ("expired within the leeway", claim("exp", at(-30))),
        ("made a little later than now", claim("iat", at(30))),
        ("a time with a fraction", claim("iat", json!(now() as f64 + 0.5))),
        ("no key id", header(json!({ "alg": "ES256" }))),
        (
            "the other key",
            Box::new(|claims| rsa.token(&json!({ "alg": "RS256", "kid": "rsa" }), &claims.to_string())),
        ),
    ];
    for (what, made) in &good {
        let mut browser = Browser::default();
        let question = browser.asks(&server, "/sign-in/start");
        let reply = browser.sends(&server, &question, &made(&question.claims(ID)));
        assert_eq!(landed(&reply), "/", "{what}");
        assert!(browser.is_signed_in(&server), "{what}");
    }

    let public = |signer: &Signer| match signer {
        Signer::Rsa(key) => key.public().as_ref().to_vec(),
        Signer::P256(key) => key.public_key().as_ref().to_vec(),
        Signer::Ed25519(key) => key.public_key().as_ref().to_vec(),
    };
    let shared = |secret: Vec<u8>, kid: &'static str| -> Made {
        Box::new(move |claims| {
            let named = json!({ "alg": "HS256", "kid": kid });
            let signed = format!("{}.{}", b64(named.to_string().as_bytes()), b64(claims.to_string().as_bytes()));
            let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &secret);
            format!("{signed}.{}", b64(ring::hmac::sign(&key, signed.as_bytes()).as_ref()))
        })
    };
    let bad: Vec<(&str, &str, Made)> = vec![
        ("another issuer", "issuer", claim("iss", json!("https://id.other.example"))),
        ("the issuer with a slash", "issuer", claim("iss", json!(format!("{ISSUER}/")))),
        ("no issuer", "lacks", claim("iss", Value::Null)),
        (
            "for another server",
            "another client",
            claim("aud", json!("https://photos.other.example")),
        ),
        (
            "for this server and another",
            "another client",
            claim("aud", json!([us, "https://photos.other.example"])),
        ),
        ("for nobody", "another client", claim("aud", json!([]))),
        ("no audience", "lacks", claim("aud", Value::Null)),
        (
            "made for another party",
            "another client",
            claim("azp", json!("https://photos.other.example")),
        ),
        ("another nonce", "another question", claim("nonce", json!("0".repeat(64)))),
        ("no nonce", "lacks", claim("nonce", Value::Null)),
        ("expired", "expired", claim("exp", at(-61))),
        ("no expiry", "lacks", claim("exp", Value::Null)),
        ("an expiry that is text", "lacks", claim("exp", json!("4102444800"))),
        ("not valid yet", "not valid yet", claim("nbf", at(120))),
        ("made too long ago", "10 minutes ago", claim("iat", at(-662))),
        ("made later than now", "later than now", claim("iat", at(120))),
        ("not made at any time", "lacks", claim("iat", Value::Null)),
        (
            "somebody no account is tied to",
            "no account",
            claim("sub", json!("user-0002")),
        ),
        ("the id in another case", "no account", claim("sub", json!("USER-0001"))),
        ("a login name for the id", "no account", claim("sub", json!("ben"))),
        ("nobody", "lacks", claim("sub", Value::Null)),
        (
            "a claim there twice",
            "lacks",
            Box::new(|claims| {
                let text = claims.to_string();
                ec.token(
                    &json!({ "alg": "ES256" }),
                    &format!("{},\"sub\":\"{ID}\"}}", &text[..text.len() - 1]),
                )
            }),
        ),
        (
            "claims that are no object",
            "lacks",
            Box::new(|_| ec.token(&json!({ "alg": "ES256" }), "[]")),
        ),
        (
            "an algorithm the key is not for",
            "no key in jwks is for",
            header(json!({ "alg": "RS256", "kid": "k1" })),
        ),
        (
            "the other algorithm, no key id",
            "made its signature",
            header(json!({ "alg": "RS256" })),
        ),
        (
            "an algorithm nobody here checks",
            "no key in jwks is for",
            header(json!({ "alg": "ES384", "kid": "k1" })),
        ),
        (
            "another key's id",
            "no key in jwks is for",
            header(json!({ "alg": "ES256", "kid": "rsa" })),
        ),
        (
            "an unknown key's id",
            "no key in jwks is for",
            header(json!({ "alg": "ES256", "kid": "k2" })),
        ),
        (
            "something that must be understood",
            "three parts",
            header(json!({ "alg": "ES256", "crit": ["b64"], "b64": true })),
        ),
        ("no algorithm named", "three parts", header(json!({ "kid": "k1" }))),
        (
            "alg none, without a signature",
            "no key in jwks is for",
            Box::new(|claims| {
                let header = b64(json!({ "alg": "none" }).to_string().as_bytes());
                format!("{header}.{}.", b64(claims.to_string().as_bytes()))
            }),
        ),
        (
            "alg none, with one",
            "no key in jwks is for",
            header(json!({ "alg": "none", "kid": "k1" })),
        ),
        (
            "the public key as a shared secret",
            "no key in jwks is for",
            shared(public(&ec), "k1"),
        ),
        (
            "the public RSA key as one",
            "no key in jwks is for",
            shared(public(&rsa), "rsa"),
        ),
        (
            "signed by another service",
            "made its signature",
            Box::new(|claims| Signer::p256().answers(claims)),
        ),
        (
            "changed after it was signed",
            "made its signature",
            Box::new(|claims| {
                let (good, other) = (ec.answers(claims), ec.answers(&with(claims, "sub", json!("ben"))));
                let (good, other): (Vec<_>, Vec<_>) = (good.split('.').collect(), other.split('.').collect());
                format!("{}.{}.{}", good[0], good[1], other[2])
            }),
        ),
        (
            "without its signature",
            "made its signature",
            Box::new(|claims| ec.answers(claims).rsplit_once('.').unwrap().0.to_owned() + "."),
        ),
        (
            "of two parts",
            "three parts",
            Box::new(|claims| ec.answers(claims).rsplit_once('.').unwrap().0.to_owned()),
        ),
        ("of four parts", "three parts", Box::new(|claims| ec.answers(claims) + ".x")),
        ("with padding", "three parts", Box::new(|claims| ec.answers(claims) + "==")),
        ("that is no token", "three parts", Box::new(|_| "hello".to_owned())),
        ("of 8 KiB", "8 KiB", claim("extra", json!("x".repeat(6200)))),
        ("that is empty", "three parts", Box::new(|_| String::new())),
    ];
    let mut said = String::new();
    for (what, why, made) in &bad {
        let mut browser = Browser::default();
        let question = browser.asks(&server, "/sign-in/start");
        let token = made(&question.claims(ID));
        let reply = browser.sends(&server, &question, &token);
        assert_eq!(landed(&reply), "/login#sign-in=refused", "{what}");
        assert!(
            !opens_a_session(&reply) && browser.0.is_empty(),
            "{what}: {:?}",
            reply.headers
        );
        // Its own reason, not that of a check before it.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        said.push_str(why);
        said.push('\n');
        while !captured.has_said_times(why, said.lines().filter(|line| line == why).count()) {
            assert!(std::time::Instant::now() < end, "{what}: the log does not say {why:?}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // It was asked once: the good answer comes too late.
        let mut browser = Browser::default();
        let good = ec.answers(&question.claims(ID));
        assert_eq!(
            landed(&browser.sends(&server, &question, &good)),
            "/login#sign-in=stale",
            "{what}"
        );
    }

    let mut browser = Browser::default();
    let question = browser.asks(&server, "/sign-in/start");
    let state = question.asked["state"].clone();
    let host = server.addr.clone();
    let reply = browser.sends_at(&server, &[("state", &state)], &host);
    assert_eq!(landed(&reply), "/login#sign-in=refused", "no token at all");
    let question = browser.asks(&server, "/sign-in/start");
    let state = question.asked["state"].clone();
    let form = [
        ("state", state.as_str()),
        ("error", "access_denied"),
        ("error_description", "<b>no</b>"),
    ];
    let reply = browser.sends_at(&server, &form, &host);
    assert_eq!(landed(&reply), "/login#sign-in=cancelled");
    assert!(!reply.headers.iter().any(|(_, value)| value.contains("no</b>")));

    let _ = server.child.kill();
    let _ = server.child.wait();
    let log = String::from_utf8(captured.finish()).unwrap();
    assert!(
        !log.contains("access_denied") && !log.contains("eyJ") && !log.contains(ID),
        "{log}"
    );
}

#[test]
fn a_question_is_answered_once_in_time_and_by_the_browser_that_asked_it() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    // The real limits: these are not counted against the address.
    let (server, _) = start_with(&cli, &[], "durable=0,password_memory_kib=64,password_passes=1");
    let host = server.addr.clone();
    let stale = "/login#sign-in=stale";
    for _ in 0..30 {
        let mut browser = Browser::default();
        let forged = [("state", "0123"), ("id_token", "x")];
        assert_eq!(
            landed(&browser.sends_at(&server, &forged, &host)),
            stale,
            "a state nobody made"
        );
        assert_eq!(landed(&browser.sends_at(&server, &[], &host)), stale, "none at all");
    }

    let mut browser = Browser::default();
    let question = browser.asks(&server, "/sign-in/start");
    let had = browser.clone();
    let token = signer.answers(&question.claims(ID));
    assert_eq!(landed(&browser.sends(&server, &question, &token)), "/");
    assert_eq!(landed(&had.clone().sends(&server, &question, &token)), stale, "used");

    // Somebody's own good answer, put into another person's browser: it would sign that person in to
    // an account that is not theirs. With no question of its own, and with one.
    let (mut theirs, mut victim) = (Browser::default(), Browser::default());
    let question = theirs.asks(&server, "/sign-in/start");
    let token = signer.answers(&question.claims(ID));
    let reply = Browser::default().sends(&server, &question, &token);
    assert_eq!(landed(&reply), stale);
    assert!(!opens_a_session(&reply));
    let question = theirs.asks(&server, "/sign-in/start");
    let token = signer.answers(&question.claims(ID));
    victim.asks(&server, "/sign-in/start");
    let reply = victim.sends(&server, &question, &token);
    assert_eq!(landed(&reply), stale);
    assert!(!opens_a_session(&reply) && !victim.is_signed_in(&server));
    drop(server);

    let (server, _) = start_with(&cli, &[], &format!("{QUIET},outside_life_ms=1"));
    let mut browser = Browser::default();
    let question = browser.asks(&server, "/sign-in/start");
    std::thread::sleep(std::time::Duration::from_millis(20));
    let token = signer.answers(&question.claims(ID));
    assert_eq!(landed(&browser.sends(&server, &question, &token)), stale, "too late");
}

#[test]
fn a_question_asked_before_a_restart_is_forgotten_and_a_session_and_its_account_are_not() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    let server = start(&cli);
    // The port names the cookies: the same one again, as a server that is started again has.
    let port = server.addr.split(':').nth(1).unwrap().to_owned();
    let mut signed_in = Browser::signs_in(&server, &signer, ID);
    assert_eq!(
        landed(&signed_in.confirms(&server, &signer, ID, "maintenance")),
        "/admin/maintenance"
    );
    assert!(signed_in.session(&server)["confirmed_s"].as_u64().unwrap() > 290);
    let mut waiting = Browser::default();
    let question = waiting.asks(&server, "/sign-in/start");
    drop(server);

    let listen = format!("127.0.0.1:{port}");
    let again = || Server::start_listening(&cli, &["--listen", &listen], &[("FOTELA_DEBUG_TUNING", OsStr::new(QUIET))]);
    let server = again();
    let token = signer.answers(&question.claims(ID));
    assert_eq!(landed(&waiting.sends(&server, &question, &token)), "/login#sign-in=stale");
    let session = signed_in.session(&server);
    assert_eq!(session["account"]["login"], "anna");
    assert_eq!(session.get("confirmed_s"), None, "asked for once more after a restart");
    drop(server);

    // Another id ends the sessions, as a new password does.
    cli.run(&["account", "tie", "anna", "user-0009"]).ok();
    let server = again();
    assert!(!signed_in.is_signed_in(&server));
    let mut new = Browser::signs_in(&server, &signer, "user-0009");
    drop(server);
    // So does untying; and the service's answer opens nothing any more, the password does.
    cli.run_with_input(&["account", "password", "anna"], &format!("{PASSWORD}\n"))
        .ok();
    let server = again();
    assert!(!new.is_signed_in(&server));
    let question = new.asks(&server, "/sign-in/start");
    let token = signer.answers(&question.claims("user-0009"));
    assert_eq!(landed(&new.sends(&server, &question, &token)), "/login#sign-in=refused");
    let cookie = server.login("anna", PASSWORD);
    drop(server);
    // And tying ends the sessions a password opened.
    cli.run(&["account", "tie", "anna", ID]).ok();
    let server = again();
    let session = server.request("/api/v1/session", &[("Cookie", &cookie)]).json();
    assert_eq!(session.get("account"), None);
}

#[test]
fn people_who_may_not_log_in_get_the_answer_that_nobody_gets() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    create(&cli, &["cleo", "--admin"]);
    let people = ["off", "over", "gone", "untied"];
    for login in people {
        create(&cli, &[login, "--outside-id", &format!("id-{login}")]);
    }
    cli.run_with_input(&["account", "password", "untied"], &format!("{PASSWORD}\n"))
        .ok();
    let server = start(&cli);
    let cleo = server.login("cleo", PASSWORD);
    let mut before = Browser::signs_in(&server, &signer, "id-off");
    let id = |login: &str| {
        let accounts = server.request("/api/v1/accounts", &[("Cookie", &cleo)]).json();
        let found = accounts["accounts"].as_array().unwrap().iter().find(|a| a["login"] == login);
        found.unwrap()["account_id"].as_str().unwrap().to_owned()
    };
    for (login, path, body) in [
        ("off", "", json!({ "disabled": true })),
        ("over", "", json!({ "ends": "2020-01-01T00:00:00Z" })),
        ("gone", "/remove", json!({ "new_owners": [] })),
    ] {
        let path = format!("/api/v1/accounts/{}{path}", id(login));
        let reply = server.post(&path, &body.to_string(), &[("Cookie", &cleo)]);
        assert!(reply.status < 300, "{login}: {}", String::from_utf8_lossy(&reply.body));
    }
    assert!(!before.is_signed_in(&server), "turning the account off ends its sessions");
    let mut answers = Vec::new();
    for who in ["id-off", "id-over", "id-gone", "id-untied", "id-nobody"] {
        let mut browser = Browser::default();
        let question = browser.asks(&server, "/sign-in/start");
        let reply = browser.sends(&server, &question, &signer.answers(&question.claims(who)));
        assert!(browser.0.is_empty(), "{who}");
        let headers: Vec<_> = reply.headers.into_iter().filter(|(name, _)| name != "date").collect();
        answers.push((reply.status, headers, reply.body));
    }
    assert!(answers.iter().all(|answer| answer == &answers[0]), "{answers:?}");
    assert_eq!(answers[0].0, 303);

    // A message that ends their sessions is answered the same way for each of them, and for an id
    // nobody here has: that it is done, saying nothing of whether this library knows the person.
    let mut told = Vec::new();
    for who in ["id-off", "id-over", "id-gone", "id-untied", "id-nobody"] {
        let reply = says_ended(&server, &signer, &ends(&server, who));
        taken(&reply);
        let headers: Vec<_> = reply.headers.into_iter().filter(|(name, _)| name != "date").collect();
        told.push(headers);
    }
    assert!(told.iter().all(|answer| answer == &told[0]), "{told:?}");
}

#[test]
fn refused_answers_make_their_address_wait_and_nobody_who_logs_in_with_a_password() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    create(&cli, &["ben"]);
    let tuning =
        "durable=0,password_memory_kib=64,password_passes=1,login_delay_after=3,login_delay_max_ms=60000,login_lock_after=3";
    let (server, _) = start_with(&cli, &[], tuning);
    let mut asked: Vec<(Browser, Question)> = Vec::new();
    for _ in 0..4 {
        let mut browser = Browser::default();
        let question = browser.asks(&server, "/sign-in/start");
        asked.push((browser, question));
    }
    let (mut last, question) = asked.pop().unwrap();
    for (mut browser, question) in asked {
        let reply = browser.sends(&server, &question, &signer.answers(&question.claims("user-0002")));
        assert_eq!(landed(&reply), "/login#sign-in=refused");
    }
    let wait = "/login#sign-in=wait";
    let good = signer.answers(&question.claims(ID));
    assert_eq!(landed(&last.sends(&server, &question, &good)), wait);
    let reply = Browser::default().get(&server, "/sign-in/start", &server.addr);
    assert_eq!((landed(&reply), reply.header("set-cookie")), (wait, None));
    server.login("ben", PASSWORD);
}

#[test]
fn nothing_gives_a_tied_account_a_password_while_the_server_runs() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    // Cleo had a password when a link to reset it was made; and a phone, put back by hand below, that a
    // person who has one signs in with.
    create(&cli, &["cleo", "--admin"]);
    create(&cli, &["ben"]);
    let server = start(&cli);
    let cleo = server.login("cleo", PASSWORD);
    let accounts = server.request("/api/v1/accounts", &[("Cookie", &cleo)]).json();
    let ids: Vec<String> = (accounts["accounts"].as_array().unwrap().iter())
        .map(|a| a["account_id"].as_str().unwrap().to_owned())
        .collect();
    let own_password = json!({ "current": PASSWORD }).to_string();
    let made = server.post(
        &format!("/api/v1/accounts/{}/reset", ids[2]),
        &own_password,
        &[("Cookie", &cleo)],
    );
    let link = made.json()["token"].as_str().unwrap().to_owned();
    let (phone, _) = server.device_login("ben", PASSWORD, "Phone");
    let device = accounts_file(&cli)["devices"].clone();
    drop(server);
    cli.run(&["account", "tie", "ben", "user-0002"]).ok();
    let mut doc = accounts_file(&cli);
    assert_eq!(doc.get("devices"), None, "tying signs the phones out");
    doc["devices"] = device;
    std::fs::write(cli.data().join("meta/system/accounts.json"), doc.to_string()).unwrap();

    let server = start(&cli);
    let cleo = server.login("cleo", PASSWORD);
    let ben = Browser::signs_in(&server, &signer, "user-0002");
    let before = accounts_file(&cli);
    let new = "a new password";
    let bearer = format!("Bearer {phone}");
    let own = "/api/v1/account/password";
    for current in ["outside", "user-0002", PASSWORD, ""] {
        let reply = ben.posts(&server, own, &json!({ "current": current, "new": new }));
        refused(&reply, 409, "outside_account", &format!("the form, with {current:?}"));
    }
    let reply = ben.posts(&server, own, &json!({ "new": new }));
    refused(&reply, 409, "outside_account", "the form, without the old one");
    let reply = server.bare(
        "POST",
        own,
        &[("Authorization", &bearer)],
        Some(&json!({ "new": new }).to_string()),
    );
    refused(&reply, 409, "outside_account", "a phone, which needs no old one");
    let by_cleo = |path: String, body: Value| server.post(&path, &body.to_string(), &[("Cookie", &cleo)]);
    refused(
        &by_cleo(
            format!("/api/v1/accounts/{}", ids[2]),
            json!({ "password": new, "current": PASSWORD }),
        ),
        409,
        "outside_account",
        "an administrator",
    );
    refused(
        &by_cleo(format!("/api/v1/accounts/{}/reset", ids[2]), json!({ "current": PASSWORD })),
        409,
        "outside_account",
        "a new link",
    );
    for _ in 0..2 {
        let reply = server.post("/api/reset", &json!({ "token": link, "password": new }).to_string(), &[]);
        refused(&reply, 409, "outside_account", "a link from before");
    }
    assert_eq!(accounts_file(&cli), before);

    // With its login name and any password at all: what a name nobody has gets.
    let nobody = server.post(
        "/api/v1/session",
        &json!({ "login": "nobody", "password": PASSWORD }).to_string(),
        &[],
    );
    for password in ["outside", "user-0002", PASSWORD, new, "unset", ""] {
        let body = json!({ "login": "ben", "password": password });
        let reply = server.post("/api/v1/session", &body.to_string(), &[]);
        refused(&reply, 401, "wrong_login", password);
        assert_eq!(reply.body, nobody.body);
        let body = json!({ "login": "ben", "password": password, "name": "Phone" });
        refused(
            &server.bare("POST", "/api/v1/devices", &[], Some(&body.to_string())),
            401,
            "wrong_login",
            password,
        );
    }
}

#[cfg(unix)]
#[test]
fn whoever_runs_the_server_gets_no_first_link_for_a_tied_administrator() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    operated(&cli, &signer, false);
    let _server = start(&cli);
    let before = accounts_file(&cli);
    let run = cli.run(&["operator", "first-link"]);
    assert_eq!(run.code, 2, "{}", run.stdout);
    assert!(run.stderr.contains("signs in with the sign-in service"), "{}", run.stderr);
    assert_eq!(accounts_file(&cli), before);
    assert!(!cli.data().join("meta/system/links.json").exists());
}

/// Every request that asks for the password again, as the page sends it for a person who has none, with
/// the answer that says it got past that: each is about something that is not there, so none does
/// anything, but the last, which empties an empty trash.
fn asked_again(cli: &Cli, taken: std::net::SocketAddr) -> Vec<(&'static str, Value, u16)> {
    let nowhere = cli.dir.path().join("nowhere");
    let there = cli.dir.path().join("there");
    std::fs::create_dir_all(&there).unwrap();
    vec![
        (
            "/api/admin/listen",
            json!({ "listen": taken.to_string(), "origins": [], "trust_proxy": [], "password": "" }),
            0,
        ),
        (
            "/api/backup/folder",
            json!({ "dir": nowhere, "external": false, "password": "" }),
            0,
        ),
        (
            "/api/backup/copy",
            json!({ "backup_id": "x", "dir": there, "password": "" }),
            0,
        ),
        (
            "/api/admin/watch",
            json!({ "dir": nowhere, "library": "family", "delete_after_import": true, "password": "" }),
            400,
        ),
        (
            "/api/admin/watch/change",
            json!({ "dir": nowhere, "delete_after_import": true, "password": "" }),
            400,
        ),
        ("/api/admin/search/helper", json!({ "password": "", "where": "this" }), 0),
        ("/api/admin/trash/empty", json!({ "password": "" }), 202),
    ]
}

#[test]
fn where_the_password_is_asked_again_a_tied_person_signs_in_again_and_for_five_minutes_that_does() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    create(&cli, &["ben", "--admin", "--outside-id", "user-0002"]);
    create(&cli, &["cleo", "--admin"]);
    // Where it listens can be changed on the page only when no flag of `serve` says it.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let config = std::fs::read_to_string(cli.data().join("config.toml")).unwrap();
    configure(
        &cli,
        &format!("{config}\n[serve]\nlisten = \"{free}\"\norigins = [\"{HOME}\"]\n"),
    );
    let in_use = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let routes = asked_again(&cli, in_use.local_addr().unwrap());
    let source = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap();
    let asking = source.filter_map(|file| std::fs::read_to_string(file.unwrap().path()).ok());
    let asking: usize = asking.map(|text| text.matches("= password_again(").count()).sum();
    assert_eq!(
        asking,
        routes.len(),
        "a route asks for the password again and is not tried here"
    );
    let tuning = format!("{QUIET},outside_confirm_ms=3000");
    let server = Server::start_listening(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))]);
    let mut anna = Browser::signs_in(&server, &signer, ID);
    let mut ben = Browser::signs_in(&server, &signer, "user-0002");
    let all_refused = |browser: &Browser, what: &str| {
        for (path, body, _) in &routes {
            for password in ["", "outside", ID, PASSWORD] {
                let mut body = body.clone();
                body["password"] = password.into();
                refused(
                    &browser.posts(&server, path, &body),
                    403,
                    "sign_in_again",
                    &format!("{what}: {path}"),
                );
            }
        }
    };
    all_refused(&anna, "not confirmed");

    // Ben's confirmation is Ben's; and Ben's answer to Anna's question confirms nobody, opens no session
    // and leaves Anna signed in.
    assert_eq!(
        landed(&ben.confirms(&server, &signer, "user-0002", "address")),
        "/admin/address"
    );
    assert!(ben.session(&server)["confirmed_s"].is_u64());
    all_refused(&anna, "somebody else's");
    let reply = anna.confirms(&server, &signer, "user-0002", "maintenance");
    assert_eq!(landed(&reply), "/admin/maintenance#sign-in=refused");
    assert!(!opens_a_session(&reply));
    let session = anna.session(&server);
    assert_eq!(
        (&session["account"]["login"], session.get("confirmed_s")),
        (&json!("anna"), None)
    );
    all_refused(&anna, "somebody else's answer");
    // Her other session is not the one that asked.
    let elsewhere = Browser::signs_in(&server, &signer, ID);

    // The service must say that she proved it just now.
    let question = anna.asks(&server, "/sign-in/start?again=1&to=maintenance");
    assert_eq!(
        (question.asked["prompt"].as_str(), question.asked["max_age"].as_str()),
        ("login", "0")
    );
    for proved in [Value::Null, json!(now() - 302), json!(now() + 120)] {
        let question = anna.asks(&server, "/sign-in/start?again=1&to=maintenance");
        let claims = with(&question.claims(ID), "auth_time", proved.clone());
        let reply = anna.sends(&server, &question, &signer.answers(&claims));
        assert_eq!(landed(&reply), "/admin/maintenance#sign-in=refused", "{proved}");
    }
    all_refused(&anna, "an answer that does not say so");

    let reply = anna.confirms(&server, &signer, ID, "maintenance");
    assert_eq!(landed(&reply), "/admin/maintenance");
    assert!(!opens_a_session(&reply), "it is the session there was");
    all_refused(&elsewhere, "confirmed in another session");
    // Nor is a phone she adds from the session that is confirmed.
    let phone = adds_a_phone(&anna, &server, "anna");
    for (path, body, _) in &routes {
        let reply = phone_asks(&server, &phone, "POST", path, Some(body));
        refused(&reply, 403, "sign_in_again", &format!("a phone: {path}"));
    }
    assert!(
        anna.session(&server)["confirmed_s"].is_u64(),
        "the session was confirmed all along"
    );
    for (path, body, status) in &routes {
        // Whatever the route says now, it is not about the password; three depend on the tools beside it.
        anna.confirms(&server, &signer, ID, "maintenance");
        let reply = anna.posts(&server, path, body);
        let said = String::from_utf8_lossy(&reply.body).into_owned();
        assert_ne!(reply.header("fotela-code"), Some("sign_in_again"), "{path}: {said}");
        assert!(reply.status != 401 && reply.status != 403, "{path}: {} {said}", reply.status);
        assert!(*status == 0 || reply.status == *status, "{path}: {} {said}", reply.status);
    }

    std::thread::sleep(std::time::Duration::from_millis(3100));
    assert_eq!(anna.session(&server).get("confirmed_s"), None);
    all_refused(&anna, "an old one");

    // Who has a password is asked for it, and there is no other way for them.
    let mut cleo = Browser::default();
    let (name, value) = server
        .login("cleo", PASSWORD)
        .split_once('=')
        .map(|(n, v)| (n.to_owned(), v.to_owned()))
        .unwrap();
    cleo.0.insert(name, value);
    assert_eq!(cleo.session(&server)["account"].get("outside"), None);
    let question = cleo.asks(&server, "/sign-in/start?again=1&to=maintenance");
    assert_eq!(question.asked.get("prompt"), None, "to them it is an ordinary sign-in");
    let empty = |password: &str| cleo.posts(&server, "/api/admin/trash/empty", &json!({ "password": password }));
    refused(&empty(""), 403, "wrong_current", "no password");
    assert_eq!(empty(PASSWORD).status, 202);
}

#[test]
fn a_tied_person_adds_a_folder_to_watch_or_to_show_and_moves_photos_in_without_signing_in_again() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    let folder = |name: &str| {
        let dir = cli.dir.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    };
    let server = start(&cli);
    let mut anna = Browser::signs_in(&server, &signer, ID);
    assert_eq!(anna.session(&server).get("confirmed_s"), None);
    for (path, body, status) in [
        (
            "/api/admin/libraries",
            json!({ "slug": "films", "external_root": folder("films") }),
            201,
        ),
        (
            "/api/admin/watch",
            json!({ "dir": folder("phone"), "library": "family", "delete_after_import": false }),
            201,
        ),
        (
            "/api/admin/migrate",
            json!({ "source": "takeout", "folder": folder("export"), "library": "family", "apply": false }),
            202,
        ),
    ] {
        let reply = anna.posts(&server, path, &body);
        assert_eq!(reply.status, status, "{path}: {}", String::from_utf8_lossy(&reply.body));
    }
}

#[test]
fn a_tied_administrator_gives_power_away_only_where_they_have_just_signed_in_again() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    for login in ["dora", "emil"] {
        create(&cli, &[login]);
    }
    let ids: Vec<String> = (accounts_file(&cli)["accounts"].as_array().unwrap().iter())
        .map(|a| a["account_id"].as_str().unwrap().to_owned())
        .collect();
    let [_, dora, emil] = &ids[..] else { panic!("{ids:?}") };
    let new = "one the administrator sets";
    let changes = [
        (
            "/api/v1/invitations".to_owned(),
            json!({ "name": "Finn", "role": "administrator" }),
            201,
        ),
        (format!("/api/v1/accounts/{dora}/reset"), json!({}), 201),
        (format!("/api/v1/accounts/{dora}"), json!({ "password": new }), 200),
        (format!("/api/v1/accounts/{emil}"), json!({ "role": "administrator" }), 200),
        (
            "/api/v1/accounts".to_owned(),
            json!({ "login": "gus", "name": "Gus", "role": "administrator", "password": new }),
            201,
        ),
    ];
    let server = start_for_phones(&cli);
    let mut anna = Browser::signs_in(&server, &signer, ID);
    let phone = adds_a_phone(&anna, &server, "anna");
    let before = accounts_file(&cli);
    let all_refused = |send: &dyn Fn(&str, &Value) -> Reply, what: &str| {
        for (path, body, _) in &changes {
            refused(&send(path, body), 403, "sign_in_again", &format!("{what}: {path}"));
            // More than a login takes before it makes an address wait: it is no password that is tried.
            for current in ["", "outside", ID, PASSWORD, new] {
                let mut body = body.clone();
                body["current"] = current.into();
                refused(
                    &send(path, &body),
                    403,
                    "sign_in_again",
                    &format!("{what}, {current:?}: {path}"),
                );
            }
        }
        assert_eq!(accounts_file(&cli)["accounts"], before["accounts"], "{what}");
    };
    all_refused(&|path, body| anna.posts(&server, path, body), "not confirmed");
    assert_eq!(landed(&anna.confirms(&server, &signer, ID, "family")), "/family");
    all_refused(
        &|path, body| phone_asks(&server, &phone, "POST", path, Some(body)),
        "a phone of hers, while the browser is confirmed",
    );
    // What gives nothing away goes on from the phone.
    let member = json!({ "name": "Hugo", "role": "member" });
    let invited = phone_asks(&server, &phone, "POST", "/api/v1/invitations", Some(&member));
    assert_eq!(invited.status, 201, "{}", String::from_utf8_lossy(&invited.body));

    assert!(anna.session(&server)["confirmed_s"].is_u64());
    for (path, body, status) in &changes {
        let reply = anna.posts(&server, path, body);
        assert_eq!(reply.status, *status, "{path}: {}", String::from_utf8_lossy(&reply.body));
    }
    server.login("dora", new);
    let role = |login: &str| {
        let doc = accounts_file(&cli);
        let of = doc["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["login"] == login)
            .cloned();
        of.unwrap()["role"].clone()
    };
    assert_eq!((role("emil"), role("gus")), (json!("administrator"), json!("administrator")));
}

#[test]
fn a_person_comes_back_to_a_screen_of_the_page_and_nowhere_else() {
    let signer = Signer::ed25519();
    let cli = tied(&signer);
    let server = start(&cli);
    let mut anna = Browser::signs_in(&server, &signer, ID);
    for (to, path) in [
        ("backup", "/admin/backup"),
        ("imports", "/admin/imports"),
        ("family", "/family"),
        ("//evil.example", "/"),
        ("https://evil.example/", "/"),
        ("%2F%2Fevil.example", "/"),
        ("/admin/backup", "/"),
        ("", "/"),
    ] {
        assert_eq!(landed(&anna.confirms(&server, &signer, ID, to)), path, "{to}");
    }
    // Without a session it is an ordinary sign-in, and brings the person back too.
    let mut browser = Browser::default();
    let question = browser.asks(&server, "/sign-in/start?again=1&to=backup");
    assert_eq!(question.asked.get("prompt"), None);
    let reply = browser.sends(&server, &question, &signer.answers(&question.claims(ID)));
    assert_eq!(landed(&reply), "/admin/backup");
    assert!(browser.is_signed_in(&server) && browser.session(&server).get("confirmed_s").is_none());
}

#[test]
fn the_one_route_for_another_sites_form_takes_a_form_and_the_others_still_do_not() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    let server = start(&cli);
    let foreign = [
        ("Origin", "https://id.example"),
        ("Content-Type", "application/x-www-form-urlencoded"),
    ];
    let json_too = [("Origin", "https://id.example"), ("Content-Type", "application/json")];
    assert_eq!(server.bare("POST", "/sign-in/back", &json_too, Some("{}")).status, 415);
    assert_eq!(server.bare("POST", "/sign-in/back", &[], Some("{}")).status, 415);
    let long = format!("state=1&id_token={}", "x".repeat(17 * 1024));
    let reply = server.bare("POST", "/sign-in/back", &foreign, Some(&long));
    assert_eq!(landed(&reply), "/login#sign-in=stale");
    let twice = server.bare("POST", "/sign-in/back", &foreign, Some("state=1&state=2"));
    assert_eq!(landed(&twice), "/login#sign-in=stale");
    assert_eq!(server.get("/sign-in/back").status, 405);
    for (method, path) in [
        ("OPTIONS", "/sign-in/back"),
        ("POST", "/sign-in/start"),
        ("POST", "/api/v1/session"),
        ("POST", "/api/admin/trash/empty"),
        ("DELETE", "/api/v1/session"),
        ("POST", "/sign-in/back/"),
    ] {
        let reply = server.bare(method, path, &foreign, Some(""));
        refused(&reply, 403, "not_from_page", &format!("{method} {path}"));
    }
}

#[cfg(unix)]
#[test]
fn signing_in_and_signing_in_again_go_on_while_the_server_is_look_only() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    operated(&cli, &signer, true);
    let server = start(&cli);
    let mut anna = Browser::signs_in(&server, &signer, ID);
    assert_eq!(anna.session(&server)["look_only"], true);
    assert_eq!(landed(&anna.confirms(&server, &signer, ID, "backup")), "/admin/backup");
    assert!(anna.session(&server)["confirmed_s"].is_u64());
}

/// Listening on this computer behind a proxy, as a server that phones reach.
const HOME: &str = "https://photos.example";

fn start_for_phones(cli: &Cli) -> Server {
    let args = ["--listen", "127.0.0.1:0", "--origin", HOME];
    Server::start_captured_listening(cli, &args, &[("FOTELA_DEBUG_TUNING", OsStr::new(QUIET))]).0
}

/// The token of a phone that logs in with a code from `browser`'s page, whose person is `login`.
fn adds_a_phone(browser: &Browser, server: &Server, login: &str) -> String {
    let made = browser.posts(server, "/api/v1/devices/code", &json!({}));
    assert_eq!(made.status, 201, "{}", String::from_utf8_lossy(&made.body));
    let made = made.json();
    assert_eq!(made["origin"], HOME);
    let body = json!({ "code": made["code"], "name": "Anna's phone" }).to_string();
    let reply = server.bare("POST", "/api/v1/devices", &[], Some(&body));
    assert_eq!(reply.status, 201, "{}", String::from_utf8_lossy(&reply.body));
    let logged_in = reply.json();
    assert_eq!(
        (&logged_in["account"]["login"], &logged_in["account"]["outside"]),
        (&json!(login), &json!(true))
    );
    logged_in["token"].as_str().unwrap().to_owned()
}

fn phone_asks(server: &Server, token: &str, method: &str, path: &str, body: Option<&Value>) -> Reply {
    let bearer = format!("Bearer {token}");
    let body = body.map(Value::to_string);
    server.bare(method, path, &[("Authorization", &bearer)], body.as_deref())
}

#[test]
fn a_tied_person_adds_a_phone_with_a_code_and_it_stays_until_the_tie_changes() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    let phone = {
        let server = start_for_phones(&cli);
        let mut anna = Browser::signs_in(&server, &signer, ID);
        let phone = adds_a_phone(&anna, &server, "anna");
        let listed = anna.get(&server, "/api/v1/devices", &server.addr.clone()).json();
        assert_eq!(
            (&listed["devices"][0]["by"], listed["devices"].as_array().unwrap().len()),
            (&json!("code"), 1)
        );

        let password = json!({ "new": "one from the phone" });
        let given = phone_asks(&server, &phone, "POST", "/api/v1/account/password", Some(&password));
        refused(&given, 409, "outside_account", "a password from the phone");
        phone
    };
    let shown = |server: &Server| phone_asks(server, &phone, "GET", "/api/v1/libraries", None).status;
    assert_eq!(shown(&start_for_phones(&cli)), 200, "after a restart");
    cli.run(&["account", "tie", "anna", "user-0002"]).ok();
    assert_eq!(
        shown(&start_for_phones(&cli)),
        401,
        "the account is somebody else's at the service"
    );
}

#[cfg(unix)]
#[test]
fn a_tied_person_adds_a_phone_while_the_server_is_look_only() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    operated(&cli, &signer, true);
    let server = start_for_phones(&cli);
    let anna = Browser::signs_in(&server, &signer, ID);
    let phone = adds_a_phone(&anna, &server, "anna");
    assert_eq!(phone_asks(&server, &phone, "GET", "/api/v1/libraries", None).status, 200);
    let cancelled = anna.posts(&server, "/api/v1/devices/code/cancel", &json!({}));
    assert_eq!(cancelled.status, 204, "{}", String::from_utf8_lossy(&cancelled.body));
}

#[test]
fn neither_the_log_nor_an_answer_holds_a_token_a_state_a_cookie_or_an_id() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    create(&cli, &["ben"]);
    let (mut server, captured) = start_with(&cli, &[], QUIET);
    let mut secrets = vec![ID.to_owned()];
    let mut anna = Browser::default();
    let mut said = Vec::new();
    for (path, who) in [
        ("/sign-in/start", "user-0002"),
        ("/sign-in/start", ID),
        ("/sign-in/start?again=1&to=backup", ID),
        ("/sign-in/start?again=1&to=backup", "user-0002"),
    ] {
        let question = anna.asks(&server, path);
        let mut claims = question.claims(who);
        claims["auth_time"] = now().into();
        let token = signer.answers(&claims);
        secrets.extend(token.split('.').map(str::to_owned));
        secrets.extend([question.asked["state"].clone(), question.asked["nonce"].clone()]);
        secrets.extend(anna.0.values().cloned());
        let reply = anna.sends(&server, &question, &token);
        said.extend_from_slice(landed(&reply).as_bytes());
        said.extend_from_slice(&reply.body);
        secrets.extend(anna.0.values().cloned());
    }
    secrets.push("user-0002".into());
    let host = server.addr.clone();
    for path in [
        "/api/v1/session",
        "/api/v1/accounts",
        "/api/v1/family",
        "/api/admin/server",
        "/api/v1/server",
    ] {
        let reply = anna.get(&server, path, &host);
        assert_eq!(reply.status, 200, "{path}");
        said.extend_from_slice(&reply.body);
    }
    assert_eq!(
        anna.get(&server, "/api/v1/accounts", &host).json()["accounts"][0]["outside"],
        true
    );
    // And a message that ends sessions, one refused and one taken: nothing of either is logged.
    let mut no_events = ends(&server, ID);
    no_events["events"] = json!({});
    for claims in [no_events, ends(&server, "user-0002")] {
        let token = signer.message(&claims);
        secrets.extend(token.split('.').map(str::to_owned));
        let reply = sends_ended(&server, &[("logout_token", &token)]);
        said.extend_from_slice(&reply.body);
    }
    let _ = server.child.kill();
    let _ = server.child.wait();
    let log = captured.finish();
    let text = String::from_utf8_lossy(&log);
    assert!(text.contains("sign-in: an answer from the sign-in service was refused"));
    assert!(
        text.contains("sign-in: a message that ends sessions was refused: its token does not say that it ends sessions"),
        "{text}"
    );
    said.extend_from_slice(&log);
    said.extend_from_slice(cli.run(&["account", "list"]).stdout.as_bytes());
    said.extend_from_slice(cli.run(&["account", "list", "--json"]).stdout.as_bytes());
    let said = String::from_utf8_lossy(&said);
    for secret in secrets {
        assert!(!said.contains(&secret), "{secret} is in:\n{said}");
    }
    // Nor does the file of the sessions, which holds hashes.
    let kept = std::fs::read_to_string(cli.data().join("db/sessions.json")).unwrap();
    assert!(!kept.contains(ID) && anna.0.values().all(|value| !kept.contains(value)));
}

#[test]
fn a_service_that_cannot_be_used_as_written_stops_serve_and_says_why_without_the_key() {
    let (rsa, ec) = (Signer::rsa(), Signer::p256());
    let cli = tied(&ec);
    let jwk = ec.jwk("k1");
    let set = |keys: Value| table(&json!({ "keys": keys }), "");
    let good = set(json!([jwk]));
    let private = "c2VjcmV0LXNlY3JldC1zZWNyZXQ";
    let mut with_d = jwk.clone();
    with_d["d"] = private.into();
    let mut weak = rsa.jwk("k1");
    weak["n"] = b64(&[0xC1; 128]).into();
    let mut short = jwk.clone();
    short["x"] = "AAAA".into();
    let mut for_encryption = jwk.clone();
    for_encryption["use"] = "enc".into();
    let mut p384 = jwk.clone();
    p384["crv"] = "P-384".into();
    // A port in use: were one of these taken, `serve` would stop there and say so, not run on.
    let in_use = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = in_use.local_addr().unwrap().port().to_string();
    let insecure = |key: &str| good.replace(&format!("{key} = \"https://"), &format!("{key} = \"http://"));
    for (text, why) in [
        (
            format!("{good}scope = \"email\"\n"),
            "[sign_in] has \"scope\", which this version does not know",
        ),
        (good.replace("name = \"Example sign-in\"\n", ""), "[sign_in] has no name"),
        (good.replace("Example sign-in", " "), "name is not"),
        (insecure("issuer"), "issuer is not https"),
        (insecure("authorize"), "authorize is not https"),
        (
            good.replace("https://id.example/authorize?tenant=7", "/authorize"),
            "authorize is not an address",
        ),
        (
            good.replace("https://id.example/authorize?tenant=7", "https://id.example@evil.example/"),
            "authorize is not an address",
        ),
        (good.replace("?tenant=7", "#tenant"), "authorize is not an address"),
        (format!("{good}client_id = \"a b\"\n"), "client_id is not"),
        (table(&json!("no"), ""), "jwks is not a JWK set"),
        (good.replace("'''{", "'''{{"), "jwks is not JSON"),
        (set(json!([])), "jwks has no key that can be used"),
        (set(json!([for_encryption, p384])), "jwks has no key that can be used"),
        (set(json!([jwk, with_d])), "key 2 is a private or a shared key"),
        (
            set(json!([{ "kty": "oct", "k": private, "alg": "HS256" }])),
            "key 1 is a private or a shared key",
        ),
        (
            set(json!([jwk, weak])),
            "key 2 is an RSA key of 1024 bits: it must have at least 2048",
        ),
        (
            set(json!([short])),
            "key 1 is a P-256 key whose x and y are not 32 bytes each",
        ),
        (set(json!([{ "kid": "k1" }])), "key 1 has no kty"),
    ] {
        configure(&cli, &text);
        let run = cli.run(&["serve", "--port", &port]);
        assert_ne!(run.code, 0, "{why}");
        assert!(run.stderr.contains(why), "{why}: {}", run.stderr);
        assert!(
            !run.stderr.contains("serving at") && !run.stdout.contains("serving at"),
            "{why}"
        );
        assert!(!run.stderr.contains(private), "{}", run.stderr);
    }
    // Keys for something else are passed over beside one that is good, and http does on this computer.
    let mut enc = rsa.jwk("e1");
    enc["use"] = "enc".into();
    let mixed = set(json!([enc, { "kty": "EC", "crv": "P-521", "x": "AA", "y": "AA" }, jwk]));
    configure(
        &cli,
        &mixed.replace("authorize = \"https://id.example/", "authorize = \"http://localhost:9000/"),
    );
    let server = start(&cli);
    assert!(Browser::signs_in(&server, &ec, ID).is_signed_in(&server));
    drop(server);

    // An account tied to a service that is not there: it is said, and the family still gets in.
    configure(&cli, "");
    create(&cli, &["ben"]);
    let (server, captured) = start_with(&cli, &[], QUIET);
    server.login("ben", PASSWORD);
    until("the log to name the missing service", || {
        captured.has_said("config.toml names none ([sign_in])")
    });
}

#[test]
fn a_message_from_the_service_signs_the_persons_browsers_out_and_nobody_elses() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    create(&cli, &["ben"]);
    create(&cli, &["cleo", "--outside-id", "user-0002"]);
    let server = start(&cli);
    let mut one = Browser::signs_in(&server, &signer, ID);
    let mut two = Browser::signs_in(&server, &signer, ID);
    let mut cleo = Browser::signs_in(&server, &signer, "user-0002");
    let ben = server.login("ben", PASSWORD);

    taken(&says_ended(&server, &signer, &ends(&server, ID)));

    assert!(!one.is_signed_in(&server), "the browser that had the library open");
    assert!(!two.is_signed_in(&server), "and the other one");
    assert!(cleo.is_signed_in(&server), "another id at the same service");
    let ben_now = server.request("/api/v1/session", &[("Cookie", &ben)]).json();
    assert_eq!(ben_now["account"]["login"], "ben", "an account with a password");

    // The person signs in again at once: a password changed there is no reason to keep them out.
    // A token says the second and no more, so the answer has to be of a second after the event.
    let mut again = Browser::default();
    let question = again.asks(&server, "/sign-in/start");
    let mut made_after = question.claims(ID);
    made_after["iat"] = (now() + 1).into();
    assert_eq!(landed(&again.sends(&server, &question, &signer.answers(&made_after))), "/");
    assert!(again.is_signed_in(&server));

    // A session cookie on the message changes nothing: the signature is what it is judged by.
    let mut later = ends(&server, ID);
    later["toe"] = (now() + 1).into();
    let cookies = again.header();
    let sent = [
        ("Content-Type", "application/x-www-form-urlencoded"),
        ("Cookie", cookies.as_str()),
    ];
    let body = format!("logout_token={}", escaped(&signer.message(&later)));
    taken(&server.bare("POST", "/sign-in/ended", &sent, Some(&body)));
    assert!(!again.is_signed_in(&server));
}

#[test]
fn a_message_ends_the_sessions_up_to_the_moment_it_names_and_no_later_one() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    let server = start(&cli);
    let mut early = Browser::default();
    let question = early.asks(&server, "/sign-in/start");
    let mut made_long_ago = question.claims(ID);
    made_long_ago["iat"] = (now() - 60).into();
    assert_eq!(landed(&early.sends(&server, &question, &signer.answers(&made_long_ago))), "/");
    let mut late = Browser::signs_in(&server, &signer, ID);

    // It happened after the first sign-in and before the second (`toe`, RFC 8417).
    let mut claims = ends(&server, ID);
    claims["toe"] = (now() - 30).into();
    taken(&says_ended(&server, &signer, &claims));

    assert!(!early.is_signed_in(&server), "signed in before it happened");
    assert!(late.is_signed_in(&server), "signed in after it happened");
    // A moment outside every clock is taken for what it says, and ends nothing from after it.
    let mut absurd = ends(&server, ID);
    absurd["toe"] = json!(-1e300);
    taken(&says_ended(&server, &signer, &absurd));
    assert!(late.is_signed_in(&server), "a message about the beginning of time");
    // The same message again, and one about a moment before it, leave that session alone.
    taken(&says_ended(&server, &signer, &claims));
    assert!(late.is_signed_in(&server), "a message that comes twice ends no more");
}

#[test]
fn an_answer_made_before_a_message_opens_no_session() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    let server = start(&cli);
    let mut browser = Browser::default();
    let question = browser.asks(&server, "/sign-in/start");
    let answer = signer.answers(&question.claims(ID));

    // The service answered, and said the sessions end, before the browser came back with it.
    taken(&says_ended(&server, &signer, &ends(&server, ID)));

    let reply = browser.sends(&server, &question, &answer);
    assert_eq!(landed(&reply), "/login#sign-in=refused");
    assert!(!opens_a_session(&reply), "an answer from before it opens nothing");
    assert!(!browser.is_signed_in(&server));
}

#[test]
fn a_live_code_for_a_phone_and_an_approval_that_waits_are_dead_after_a_message() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    let server = start_for_phones(&cli);
    let anna = Browser::signs_in(&server, &signer, ID);
    let phone = adds_a_phone(&anna, &server, "anna");
    // A code read by a phone that has not sent it yet, and a sign-in a phone has approved.
    let made = anna.posts(&server, "/api/v1/devices/code", &json!({}));
    assert_eq!(made.status, 201, "{}", String::from_utf8_lossy(&made.body));
    let code = made.json()["code"].as_str().unwrap().to_owned();
    let asking = server
        .post("/api/v1/sign-in", "{}", &[("User-Agent", "Firefox on a test")])
        .json();
    let seen = phone_asks(
        &server,
        &phone,
        "POST",
        "/api/v1/sign-in/look",
        Some(&json!({ "code": asking["code"] })),
    );
    assert_eq!(seen.status, 200, "{}", String::from_utf8_lossy(&seen.body));
    let yes = json!({ "code": asking["code"], "answer": "yes", "number": asking["number"] });
    let approved = phone_asks(&server, &phone, "POST", "/api/v1/sign-in/approve", Some(&yes));
    assert_eq!(approved.status, 204, "{}", String::from_utf8_lossy(&approved.body));

    // No phones event: the phone that is logged in already stays, and both of these still go.
    taken(&says_ended(&server, &signer, &ends(&server, ID)));

    let sent = json!({ "code": code, "name": "Anna's phone" }).to_string();
    let traded = server.bare("POST", "/api/v1/devices", &[], Some(&sent));
    assert_eq!(
        traded.status,
        404,
        "a code made before the message: {}",
        String::from_utf8_lossy(&traded.body)
    );
    let waited = server.post(
        "/api/v1/sign-in/wait",
        &json!({ "secret": asking["secret"] }).to_string(),
        &[],
    );
    assert_eq!(
        waited.status,
        404,
        "an approval from before it: {}",
        String::from_utf8_lossy(&waited.body)
    );
    assert!(!opens_a_session(&waited));
    assert_eq!(
        accounts_file(&cli)["devices"].as_array().unwrap().len(),
        1,
        "the phone that was logged in"
    );
    assert_eq!(phone_asks(&server, &phone, "GET", "/api/v1/libraries", None).status, 200);
}

/// A request whose head the server has let in and whose body it is waiting for. `who`: the header
/// that says who asks.
fn let_in(server: &Server, path: &str, who: &str, body: &str) -> TcpStream {
    let mut stream = TcpStream::connect(&server.addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {0}\r\nConnection: close\r\n{who}\r\nContent-Type: application/json\r\n\
         Content-Length: {1}\r\nExpect: 100-continue\r\n\r\n",
        server.addr,
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    // The server asks for the body once a handler reads it, so the guard has let the request in.
    let asks = b"HTTP/1.1 100 Continue\r\n\r\n";
    let mut said = vec![0; asks.len()];
    stream.read_exact(&mut said).unwrap();
    assert_eq!(said, asks, "{}", String::from_utf8_lossy(&said));
    stream
}

/// Its body is sent now: the status of the answer.
fn finishes(mut stream: TcpStream, body: &str) -> u16 {
    stream.write_all(body.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer.split(' ').nth(1).unwrap().parse().unwrap()
}

/// Somebody with a stolen session or phone could otherwise begin these, wait for the owner to sign out
/// everywhere, and have a new way in.
#[test]
fn a_request_let_in_before_a_message_and_finished_after_it_makes_no_code_and_approves_nothing() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    let server = start_for_phones(&cli);
    let anna = Browser::signs_in(&server, &signer, ID);
    let phone = adds_a_phone(&anna, &server, "anna");
    let page = format!(
        "Origin: http://{}\r\nX-Fotela-Request: 1\r\nCookie: {}",
        server.addr,
        anna.header()
    );
    let bearer = format!("Authorization: Bearer {phone}");
    let asking = |browser: &str| {
        let asked = server.post("/api/v1/sign-in", "{}", &[("User-Agent", browser)]).json();
        let yes = json!({ "code": asked["code"], "answer": "yes", "number": asked["number"] });
        (asked["secret"].clone(), yes.to_string())
    };
    let ((of_page, page_yes), (of_phone, phone_yes)) = (asking("Firefox"), asking("Safari"));
    let code = let_in(&server, "/api/v1/devices/code", &page, "{}");
    let by_page = let_in(&server, "/api/v1/sign-in/approve", &page, &page_yes);
    let by_phone = let_in(&server, "/api/v1/sign-in/approve", &bearer, &phone_yes);

    let mut claims = ends(&server, ID);
    claims["events"][DEVICES_EVENT] = json!({});
    taken(&says_ended(&server, &signer, &claims));

    assert_eq!(finishes(code, "{}"), 401, "a code for a phone");
    assert_eq!(finishes(by_page, &page_yes), 401, "an approval by a session that has ended");
    assert_eq!(finishes(by_phone, &phone_yes), 401, "an approval by a phone that is gone");
    for secret in [of_page, of_phone] {
        let waited = server.post("/api/v1/sign-in/wait", &json!({ "secret": secret }).to_string(), &[]);
        assert!(!opens_a_session(&waited), "{}", String::from_utf8_lossy(&waited.body));
    }
}

#[test]
fn the_phones_end_only_when_the_message_asks_and_one_added_later_stays() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    create(&cli, &["cleo", "--outside-id", "user-0002"]);
    let server = start_for_phones(&cli);
    let anna = Browser::signs_in(&server, &signer, ID);
    let phone = adds_a_phone(&anna, &server, "anna");
    let cleo = Browser::signs_in(&server, &signer, "user-0002");
    let cleos_phone = adds_a_phone(&cleo, &server, "cleo");
    let works = |phone: &str| phone_asks(&server, phone, "GET", "/api/v1/libraries", None).status;

    // A member of `events` whose value is no object is no event at all: every one of them is an
    // object, and this one asks for nothing.
    let mut claims = ends(&server, ID);
    claims["events"][DEVICES_EVENT] = json!(false);
    taken(&says_ended(&server, &signer, &claims));
    assert_eq!(accounts_file(&cli)["devices"].as_array().unwrap().len(), 2, "both phones");
    assert_eq!((works(&phone), works(&cleos_phone)), (200, 200));

    claims["events"][DEVICES_EVENT] = json!({});
    // A member we do not know is passed over.
    claims["events"]["https://id.example/event/something-else"] = json!({});

    taken(&says_ended(&server, &signer, &claims));

    let left = accounts_file(&cli)["devices"].clone();
    assert_eq!(left.as_array().unwrap().len(), 1, "the other person's phone is left");
    assert_eq!(works(&phone), 401, "the phone's token is not its account's any more");
    assert_eq!(works(&cleos_phone), 200, "another id at the same service");

    // The same message once more, with no phone of hers to remove: the same 200, nothing written.
    taken(&says_ended(&server, &signer, &claims));
    assert_eq!(accounts_file(&cli)["devices"], left);

    // The person signs in again and adds another phone. The service then says the same thing once
    // more, in a new token of an event two minutes old, as one that tries again for days does: it
    // takes nothing away that came after that event and the minute of leeway, and ends no session.
    let mut anna = Browser::default();
    let question = anna.asks(&server, "/sign-in/start");
    let mut made_after = question.claims(ID);
    made_after["iat"] = (now() + 1).into();
    assert_eq!(landed(&anna.sends(&server, &question, &signer.answers(&made_after))), "/");
    let again = adds_a_phone(&anna, &server, "anna");
    claims["toe"] = (now() - 120).into();
    taken(&says_ended(&server, &signer, &claims));
    assert_eq!(
        accounts_file(&cli)["devices"].as_array().unwrap().len(),
        2,
        "the phone added since, and the other person's"
    );
    assert_eq!((works(&again), works(&cleos_phone)), (200, 200));
    assert!(anna.is_signed_in(&server), "and the session opened since");
}

#[test]
fn an_id_token_is_no_message_and_a_message_is_no_answer() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    let server = start(&cli);
    let mut browser = Browser::default();
    let question = browser.asks(&server, "/sign-in/start");
    let mut signed_in = Browser::signs_in(&server, &signer, ID);

    // The service's answer, sent to the address that takes a message: it has no `events`.
    let answer = signer.answers(&question.claims(ID));
    not_held(&sends_ended(&server, &[("logout_token", &answer)]), "an id token");
    assert!(signed_in.is_signed_in(&server), "it ends nothing");

    // And the message, sent to the address that takes an answer: it has no `nonce`.
    let message = signer.message(&ends(&server, ID));
    let reply = browser.sends(&server, &question, &message);
    assert_eq!(landed(&reply), "/login#sign-in=refused");
    assert!(!opens_a_session(&reply), "a message opens no session");
    assert!(signed_in.is_signed_in(&server));
}

#[test]
fn a_message_that_does_not_hold_is_refused_and_ends_nothing() {
    let signer = Signer::p256();
    let somebody_else = Signer::ed25519();
    let cli = tied(&signer);
    let server = start(&cli);
    let mut anna = Browser::signs_in(&server, &signer, ID);
    let good = ends(&server, ID);
    let without = |name: &str| {
        let mut claims = good.clone();
        claims.as_object_mut().unwrap().remove(name);
        claims
    };
    let with = |name: &str, value: Value| {
        let mut claims = good.clone();
        claims[name] = value;
        claims
    };
    let plain = |claims: &Value| {
        let header = json!({ "alg": "none" });
        format!(
            "{}.{}.",
            b64(header.to_string().as_bytes()),
            b64(claims.to_string().as_bytes())
        )
    };
    let hashed = |claims: &Value| {
        // `HS256` is refused for what it says it is, before anything is verified.
        let header = json!({ "alg": "HS256", "kid": "k1" });
        let signed = format!(
            "{}.{}",
            b64(header.to_string().as_bytes()),
            b64(claims.to_string().as_bytes())
        );
        format!("{signed}.{}", b64(b"no shared key is ever read"))
    };
    let doubled = {
        let once = good.to_string();
        let twice = format!("{{\"jti\":\"one\",{}", &once[1..]);
        signer.message_of(&twice)
    };
    let long = "a".repeat(20 * 1024);
    for (what, token) in [
        ("another key", somebody_else.message(&good)),
        (
            "another issuer",
            signer.message(&with("iss", "https://id.example.net".into())),
        ),
        (
            "another audience",
            signer.message(&with("aud", "https://somebody.example".into())),
        ),
        ("no signature at all", plain(&good)),
        ("a shared key", hashed(&good)),
        ("expired", signer.message(&with("exp", (now() - 120).into()))),
        ("made too long ago", signer.message(&with("iat", (now() - 3600).into()))),
        ("no sub", signer.message(&without("sub"))),
        ("no jti", signer.message(&without("jti"))),
        ("no events", signer.message(&without("events"))),
        (
            "another event only",
            signer.message(&with("events", json!({ "https://id.example/other": {} }))),
        ),
        (
            "an event that is no object",
            signer.message(&with("events", json!({ LOGOUT_EVENT: true }))),
        ),
        ("a nonce", signer.message(&with("nonce", "a-made-up-one".into()))),
        ("a nonce of nothing", signer.message(&with("nonce", Value::Null))),
        (
            "it happened after it was made",
            signer.message(&with("toe", (now() + 300).into())),
        ),
        ("it happened after every clock", signer.message(&with("toe", json!(1e300)))),
        ("a claim twice", doubled),
        ("not a token at all", "nonsense".to_owned()),
    ] {
        not_held(&sends_ended(&server, &[("logout_token", &token)]), what);
        assert!(anna.is_signed_in(&server), "{what} ended a session");
    }
    // A form without the field, and one too big for the address to read.
    not_held(&sends_ended(&server, &[]), "no logout_token");
    not_held(&sends_ended(&server, &[("logout_token", &long)]), "a body over the limit");
    assert!(anna.is_signed_in(&server));
}

#[test]
fn a_refused_message_is_not_counted_by_the_login_throttle() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    create(&cli, &["ben"]);
    let tuning =
        "durable=0,password_memory_kib=64,password_passes=1,login_delay_after=3,login_delay_max_ms=60000,login_lock_after=3";
    let (server, _) = start_with(&cli, &[], tuning);
    for _ in 0..6 {
        not_held(&sends_ended(&server, &[("logout_token", "nonsense")]), "nonsense");
    }
    // Nobody is kept waiting by what a stranger sent: not a password, and not the service.
    server.login("ben", PASSWORD);
    assert!(Browser::signs_in(&server, &signer, ID).is_signed_in(&server));
}

#[test]
fn a_message_about_nobody_is_taken_and_a_server_with_no_service_has_no_such_address() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    let server = start(&cli);
    let mut anna = Browser::signs_in(&server, &signer, ID);
    taken(&says_ended(&server, &signer, &ends(&server, "user-9999")));
    assert!(anna.is_signed_in(&server), "it is about somebody else");
    // Nothing says whether the id is one this library knows: the same answer either way.
    assert_eq!(says_ended(&server, &signer, &ends(&server, ID)).body, b"");
    drop(server);

    configure(&cli, "");
    create(&cli, &["ben"]);
    let server = start(&cli);
    let reply = sends_ended(&server, &[("logout_token", "nonsense")]);
    assert_eq!(
        reply.status,
        404,
        "no service is set: {}",
        String::from_utf8_lossy(&reply.body)
    );
}

#[test]
fn an_older_builds_file_loads_and_what_a_message_ended_is_still_ended_after_a_restart() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    let server = start(&cli);
    // The port names the cookies: the same one again, as a server that is started again has.
    let listen = format!("127.0.0.1:{}", server.addr.split(':').nth(1).unwrap());
    let again = || Server::start_listening(&cli, &["--listen", &listen], &[("FOTELA_DEBUG_TUNING", OsStr::new(QUIET))]);
    let mut browser = Browser::signs_in(&server, &signer, ID);
    drop(server);

    // As a build that does not know when an answer was made wrote it.
    let path = cli.data().join("db/sessions.json");
    let mut file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for session in file["sessions"].as_array_mut().unwrap() {
        assert!(session["made"].is_number(), "this build says when the answer was made");
        session.as_object_mut().unwrap().remove("made");
    }
    std::fs::write(&path, file.to_string()).unwrap();

    let server = again();
    assert!(browser.is_signed_in(&server), "a file an older build wrote still loads");
    // Nothing says when it was made, so a message about long ago ends it all the same.
    let mut claims = ends(&server, ID);
    claims["toe"] = (now() - 3600).into();
    taken(&says_ended(&server, &signer, &claims));
    assert!(!browser.is_signed_in(&server));
    drop(server);

    let server = again();
    assert!(
        !browser.is_signed_in(&server),
        "the file is written at once, not at the next save"
    );
}

#[test]
#[cfg(unix)]
fn a_message_ends_the_sessions_and_the_phones_while_the_server_is_look_only() {
    let signer = Signer::p256();
    let cli = tied(&signer);
    operated(&cli, &signer, true);
    let server = start_for_phones(&cli);
    let mut anna = Browser::signs_in(&server, &signer, ID);
    let phone = adds_a_phone(&anna, &server, "anna");
    assert_eq!(anna.session(&server)["look_only"], true);
    let mut claims = ends(&server, ID);
    claims["events"][DEVICES_EVENT] = json!({});

    taken(&says_ended(&server, &signer, &claims));

    assert!(!anna.is_signed_in(&server));
    assert_eq!(accounts_file(&cli).get("devices"), None);
    assert_eq!(phone_asks(&server, &phone, "GET", "/api/v1/libraries", None).status, 401);
}

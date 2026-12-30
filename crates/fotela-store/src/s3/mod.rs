//! A client for S3-compatible storage: the few requests fotela makes, and no more. It knows nothing
//! of photos or keys, sends what it is given under the name it is given, and connects to nothing but
//! the address it was made for.
//!
//! Every request has time limits, and none is tried again here but a part of a large file: what a
//! lost answer means is for the caller to find out ([`Client::len`]).

mod check;
mod file;
mod health;
#[cfg(any(test, feature = "conformance"))]
pub mod pretend;
mod sign;
#[cfg(test)]
mod tests;
mod xml;

use std::cell::Cell;
use std::collections::BTreeSet;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fotela_protocol::Timestamp;
use ureq::http::{Request, Response};
use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, Body, SendBody};
use zeroize::Zeroizing;

pub(crate) use check::CHECKS;
pub use check::{Finding, Grade, SENDS, check, check_that_none_is_replaced};
pub(crate) use file::{RemoteFile, fault_in};
pub use health::{Cause, Ill};
use health::{Health, Use};

/// The SHA-256 of nothing.
const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
/// A larger file goes in parts of this size. A storage takes 10,000 parts and none under 5 MiB, so
/// this is enough for 625 GiB.
const PART: u64 = 64 << 20;
/// How often a part is sent before the file is given up.
const PART_TRIES: u32 = 3;
/// From this size on the storage is asked before the body is sent: one that is not wanted costs
/// nothing then.
const ASK_FIRST: u64 = 1 << 20;
/// More of an answer that is no file is not read. A page of a listing has 1,000 names.
const MAX_ANSWER: u64 = 8 << 20;

thread_local! {
    static NEVER_HERE: Cell<bool> = const { Cell::new(false) };
}

/// From now on this thread may not wait for a storage: a request fails, and in a debug build it
/// panics. For the thread that everybody's changes go through.
pub fn forbid_on_this_thread() {
    NEVER_HERE.set(true);
}

/// Where the files go and the key that opens it.
#[derive(Clone, PartialEq, Eq)]
pub struct Access {
    /// `https://` and a name, with a port if need be. `http://` only for this computer itself.
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    /// The folder in the bucket: every name is under it.
    pub folder: String,
    pub key_id: String,
    pub secret: Zeroizing<String>,
}

/// Without the key.
impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Access({}/{}/{})", self.endpoint, self.bucket, self.folder)
    }
}

impl Access {
    /// The key in the file at `path`: its id on the first line and its secret on the second.
    pub fn read_key(path: &std::path::Path) -> std::result::Result<Key, String> {
        let shown = path.display();
        let text = std::fs::read_to_string(path).map_err(|e| format!("{shown}: {e}"))?;
        Self::parse_key(&Zeroizing::new(text))
            .ok_or_else(|| format!("{shown}: it has to have two lines, the key's id and its secret"))
    }

    /// The two lines of a key file with this key.
    pub fn key_text(&self) -> Zeroizing<String> {
        Zeroizing::new(format!("{}\n{}\n", self.key_id, *self.secret))
    }

    /// What cannot be asked with, and why. Nothing is asked of the storage.
    pub fn wrong(&self) -> Option<(Part, String)> {
        let label = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic() && b != b'/' && b != b',');
        if let Err(why) = parse_endpoint(&self.endpoint) {
            return Some((Part::Endpoint, why));
        }
        if !is_name(&self.bucket) || self.bucket.contains('/') {
            return Some((Part::Bucket, format!("{:?} is no name of a bucket", self.bucket)));
        }
        if !is_name(&self.folder) {
            let why = "is no folder: letters, digits, '-', '.' and '_', with '/' between folders";
            return Some((Part::Folder, format!("{:?} {why}", self.folder)));
        }
        if !label(&self.region) {
            let why = "is no region; many storages take \"auto\"";
            return Some((Part::Region, format!("{:?} {why}", self.region)));
        }
        let (id, secret) = (&self.key_id, self.secret.as_str());
        if !label(id) || secret.is_empty() || secret.trim() != secret || secret.contains(char::is_control) {
            return Some((Part::Key, "the key needs an id and a secret, each on one line".into()));
        }
        None
    }

    /// The key's id and its secret from the two lines of a key file.
    pub fn parse_key(text: &str) -> Option<Key> {
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        let (id, secret) = (lines.next()?, lines.next()?);
        lines
            .next()
            .is_none()
            .then(|| (id.to_owned(), Zeroizing::new(secret.to_owned())))
    }
}

/// A key's id and its secret.
pub type Key = (String, Zeroizing<String>);

/// A part of an [`Access`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Endpoint,
    Region,
    Bucket,
    Folder,
    Key,
}

/// Why a request was not answered as asked.
#[derive(Debug, thiserror::Error)]
pub enum Fault {
    /// No answer, or none for now. Whether what was asked was done is not known.
    #[error("the storage cannot be reached: {0}")]
    Unreachable(String),
    /// Asking again gives the same.
    #[error("the storage answers {status}{}", said(.code, .message))]
    Refused { status: u16, code: String, message: String },
    #[error("the storage does not have it")]
    Missing,
    /// An answer that S3 does not give.
    #[error("the storage does not answer as S3 does: {0}")]
    Strange(String),
    /// Nothing is wrong with the storage.
    #[error("cannot read what is to be sent: {0}")]
    Local(#[source] io::Error),
}

fn said(code: &str, message: &str) -> String {
    match (code, message) {
        ("", "") => String::new(),
        (code, "") => format!(" ({code})"),
        ("", message) => format!(" ({message})"),
        (code, message) => format!(" ({code}: {message})"),
    }
}

pub type Result<T> = std::result::Result<T, Fault>;

/// What became of a file that is to be new.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Put {
    Made,
    /// The name was taken. What is there was not touched.
    AlreadyThere,
}

/// How long the client waits.
#[derive(Debug, Clone, Copy)]
pub struct Patience {
    pub connect: Duration,
    /// Without a byte sent or received.
    pub stall: Duration,
    /// For the answer once everything was sent: a storage may put the parts of a large file together
    /// first.
    pub answer: Duration,
    /// For the answer to a piece of a file that is asked for: somebody waits for it.
    pub piece: Duration,
    /// Before a part is sent again.
    pub pause: Duration,
}

impl Patience {
    /// For somebody who typed the address and looks at the page meanwhile.
    pub fn of_a_person() -> Self {
        Self {
            connect: Duration::from_secs(10),
            stall: Duration::from_secs(30),
            answer: Duration::from_secs(60),
            ..Self::default()
        }
    }
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(30),
            stall: Duration::from_secs(60),
            answer: Duration::from_secs(300),
            piece: Duration::from_secs(30),
            pause: Duration::from_secs(2),
        }
    }
}

/// A clone uses the same connections.
#[derive(Clone)]
pub struct Client {
    agent: Agent,
    access: Access,
    /// `https://name` or `https://name:port`
    base: String,
    /// The name as the `Host` header gives it.
    host: String,
    part: u64,
    pause: Duration,
    piece: Duration,
    health: Arc<Health>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Client({}/{}/{})", self.base, self.access.bucket, self.access.folder)
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The scheme and the `Host` of an endpoint. The error is for whoever wrote it.
fn parse_endpoint(endpoint: &str) -> std::result::Result<(&'static str, String), String> {
    let wrong = |why: &str| Err(format!("the address of the storage, {endpoint:?}, {why}"));
    let (scheme, rest) = match endpoint.split_once("://") {
        Some(("https", rest)) => ("https", rest),
        Some(("http", rest)) => ("http", rest),
        _ => return wrong("has to begin with https://"),
    };
    let host = rest.strip_suffix('/').unwrap_or(rest).to_ascii_lowercase();
    let plain = |c: char| c.is_ascii_alphanumeric() || "-._:[]".contains(c);
    if host.is_empty() || !host.chars().all(plain) {
        return wrong("has to be a name, with a port if need be, and nothing after it");
    }
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) if !port.ends_with(']') => (name, Some(port)),
        _ => (host.as_str(), None),
    };
    if port.is_some_and(|p| p.parse::<u16>().is_err()) {
        return wrong("has no usable port");
    }
    let bare = name.trim_start_matches('[').trim_end_matches(']');
    let here = bare == "localhost" || bare.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if scheme == "http" && !here {
        return wrong("has to begin with https://: http:// is only for a storage on this computer");
    }
    let usual = matches!((scheme, port), ("https", Some("443")) | ("http", Some("80")));
    let host = if usual { name.to_owned() } else { host.clone() };
    Ok((scheme, host))
}

/// Names of folders and files, each of letters, digits and `-._`, with `/` between them.
fn is_name(text: &str) -> bool {
    text.split('/').all(|part| {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._".contains(&b);
        !part.is_empty() && part != "." && part != ".." && part.bytes().all(plain)
    })
}

/// The certificates this computer trusts.
pub(crate) fn system_roots(whose: &str) -> std::result::Result<Vec<Certificate<'static>>, String> {
    let found = rustls_native_certs::load_native_certs();
    if found.certs.is_empty() {
        let why = found.errors.first().map(|e| format!(": {e}")).unwrap_or_default();
        return Err(format!(
            "this computer has no certificates to check {whose} address with{why}; install its CA certificates (ca-certificates on Linux)"
        ));
    }
    Ok(found
        .certs
        .iter()
        .map(|c| Certificate::from_der(c.as_ref()).to_owned())
        .collect())
}

/// What a request carries.
enum Sent<'a> {
    Nothing,
    Text(&'a str),
    Bytes {
        from: &'a mut dyn Read,
        len: u64,
        sha256: &'a str,
    },
}

/// Remembers why reading failed: the HTTP client tells only that it did.
struct Watched<'a> {
    from: &'a mut dyn Read,
    failed: Option<io::Error>,
}

impl Read for Watched<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.from.read(buf).inspect_err(|e| {
            if e.kind() != io::ErrorKind::Interrupted {
                self.failed = Some(io::Error::new(e.kind(), e.to_string()));
            }
        })
    }
}

impl Client {
    /// Connects to nothing yet. The error is for whoever wrote the settings.
    pub fn new(access: Access, patience: Patience) -> std::result::Result<Self, String> {
        if let Some((_, why)) = access.wrong() {
            return Err(why);
        }
        let (scheme, host) = parse_endpoint(&access.endpoint)?;

        #[allow(
            deprecated,
            reason = "ring is the approved provider; the deprecation only steers to aws-lc-rs"
        )]
        let mut provider = rustls::crypto::ring::default_provider();
        // TLS 1.3 only, as everywhere in fotela. `ureq` offers every version, and one without a
        // cipher is not used.
        provider.cipher_suites.retain(|suite| suite.tls13().is_some());
        let mut tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(Arc::new(provider));
        if scheme == "https" {
            tls = tls.root_certs(RootCerts::Specific(Arc::new(system_roots("the storage's")?)));
        }
        let config = Agent::config_builder()
            .tls_config(tls.build())
            .https_only(scheme == "https")
            .http_status_as_error(false)
            // An answer from elsewhere would be to a request signed for here.
            .max_redirects(0)
            .timeout_connect(Some(patience.connect))
            .timeout_per_read(Some(patience.stall))
            .timeout_per_write(Some(patience.stall))
            .timeout_recv_response(Some(patience.answer))
            .user_agent(concat!("fotela/", env!("CARGO_PKG_VERSION")))
            .build();
        Ok(Self {
            agent: config.new_agent(),
            access,
            base: format!("{scheme}://{host}"),
            host,
            part: PART,
            pause: patience.pause,
            piece: patience.piece,
            health: Arc::default(),
        })
    }

    pub(crate) fn health(&self) -> &Health {
        &self.health
    }

    fn noted<T>(&self, of: Use, outcome: Result<T>) -> Result<T> {
        self.health.note(of, &outcome);
        outcome
    }

    /// Asks for a file that is not there, to see whether the storage answers.
    pub(crate) fn greet(&self) -> Result<()> {
        match self.open_piece("greeting", 0, Some(1)) {
            Ok(_) | Err(Fault::Missing) => Ok(()),
            Err(fault) => Err(fault),
        }
    }

    /// The longest that a piece of a file is waited for.
    pub(crate) fn piece(&self) -> Duration {
        self.piece
    }

    /// The path of a file, and with no name that of the bucket.
    fn path(&self, name: Option<&str>) -> Result<String> {
        let Access { bucket, folder, .. } = &self.access;
        match name {
            None => Ok(format!("/{bucket}")),
            Some(name) if is_name(name) => Ok(format!("/{bucket}/{folder}/{name}")),
            Some(name) => Err(Fault::Strange(format!("{name:?} is no name of a file"))),
        }
    }

    fn ask(
        &self,
        method: &str,
        name: Option<&str>,
        query: &[(&str, &str)],
        more: &[(&'static str, String)],
        mut body: Sent,
    ) -> Result<Response<Body>> {
        if NEVER_HERE.get() {
            debug_assert!(false, "{method} {name:?} on a thread that may not wait for a storage");
            return Err(Fault::Unreachable("it is not asked here".into()));
        }
        let path = sign::encode(&self.path(name)?, true);
        let query = sign::query(query);
        let text_digest;
        let digest = match &body {
            Sent::Nothing => EMPTY,
            Sent::Text(text) => {
                text_digest = hex(ring::digest::digest(&ring::digest::SHA256, text.as_bytes()).as_ref());
                &text_digest
            }
            Sent::Bytes { sha256, .. } => sha256,
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let stamp = sign::stamp(Timestamp::from_unix_seconds(now as i64));
        let mut headers = vec![
            ("host", self.host.clone()),
            ("x-amz-content-sha256", digest.to_owned()),
            ("x-amz-date", stamp.clone()),
        ];
        headers.extend(more.iter().cloned());
        headers.sort();
        let signed = sign::Request {
            method,
            path: &path,
            query: &query,
            headers: &headers,
            body: digest,
        };
        let Access {
            region, key_id, secret, ..
        } = &self.access;
        let authorization = sign::authorization(&signed, region, key_id, secret, &stamp);

        let mark = if query.is_empty() { "" } else { "?" };
        let mut request = Request::builder()
            .method(method)
            .uri(format!("{}{path}{mark}{query}", self.base))
            .header("authorization", authorization);
        for (name, value) in &headers {
            request = request.header(*name, value);
        }
        let length = match &body {
            Sent::Nothing => None,
            Sent::Text(text) => Some(text.len() as u64),
            Sent::Bytes { len, .. } => Some(*len),
        };
        if let Some(length) = length {
            request = request.header("content-length", length);
            if length >= ASK_FIRST {
                request = request.header("expect", "100-continue");
            }
        }
        let strange = |e: ureq::http::Error| Fault::Strange(e.to_string());
        let mut watched = None;
        let answer = match &mut body {
            Sent::Nothing => {
                let request = request.body(SendBody::none()).map_err(strange)?;
                if method == "GET" && name.is_some() {
                    let sooner = self.agent.configure_request(request);
                    self.agent.run(sooner.timeout_recv_response(Some(self.piece)).build())
                } else {
                    self.agent.run(request)
                }
            }
            Sent::Text(text) => {
                let mut bytes = text.as_bytes();
                self.agent
                    .run(request.body(SendBody::from_reader(&mut bytes)).map_err(strange)?)
            }
            Sent::Bytes { from, .. } => {
                let from = watched.insert(Watched { from, failed: None });
                self.agent.run(request.body(SendBody::from_reader(from)).map_err(strange)?)
            }
        };
        match (answer, watched.and_then(|w| w.failed)) {
            (_, Some(failed)) => Err(Fault::Local(failed)),
            (Ok(answer), None) => Ok(answer),
            (Err(e), None) => Err(Fault::Unreachable(told(&e))),
        }
    }

    /// Creates `name` from all of `file`, unless something is there. After [`Fault::Unreachable`] it
    /// may be there all the same.
    pub fn put_new(&self, name: &str, file: &mut (impl Read + Seek)) -> Result<Put> {
        let len = file.seek(SeekFrom::End(0)).map_err(Fault::Local)?;
        if len > self.part {
            return self.put_parts(name, file, len);
        }
        let sha256 = digest(file, 0, len)?;
        file.rewind().map_err(Fault::Local)?;
        self.put_whole(name, file, len, &sha256)
    }

    fn put_whole(&self, name: &str, from: &mut dyn Read, len: u64, sha256: &str) -> Result<Put> {
        let body = Sent::Bytes { from, len, sha256 };
        self.noted(
            Use::Store,
            self.ask("PUT", Some(name), &[], &[("if-none-match", "*".into())], body)
                .and_then(made),
        )
    }

    fn put_parts(&self, name: &str, file: &mut (impl Read + Seek), len: u64) -> Result<Put> {
        let upload = self.start_parts(name)?;
        let sent = (|| {
            let mut tags = Vec::new();
            for (n, from) in (0..len).step_by(self.part as usize).enumerate() {
                let size = self.part.min(len - from);
                let sha256 = digest(file, from, size)?;
                let mut tries = 1;
                let tag = loop {
                    file.seek(SeekFrom::Start(from)).map_err(Fault::Local)?;
                    match self.put_part(name, &upload, n as u32 + 1, &mut file.by_ref().take(size), size, &sha256) {
                        Err(Fault::Unreachable(_)) if tries < PART_TRIES => {
                            std::thread::sleep(self.pause);
                            tries += 1;
                        }
                        other => break other?,
                    }
                };
                tags.push(tag);
            }
            self.finish_parts(name, &upload, &tags)
        })();
        if !matches!(sent, Ok(Put::Made)) {
            // What cannot be removed now is found by `unfinished`.
            let _ = self.give_up_parts(name, &upload);
        }
        sent
    }

    /// Begins a file that is sent in parts, and gives the id they are sent under.
    pub fn start_parts(&self, name: &str) -> Result<String> {
        // An empty text and not `Nothing`: a POST without a length is sent in chunks, which a storage may
        // refuse, and which leaves bytes on the connection for one that does not read them.
        let answer = self.ask("POST", Some(name), &[("uploads", "")], &[], Sent::Text(""));
        let xml = self.noted(Use::Store, answer.and_then(fine).and_then(whole))?;
        xml::text(&xml, "UploadId").ok_or_else(|| Fault::Strange("a file in parts gets no id".into()))
    }

    /// Sends part `number`, from 1, and gives its tag. Sent again it takes the place of the first.
    pub fn put_part(&self, name: &str, upload: &str, number: u32, from: &mut dyn Read, len: u64, sha256: &str) -> Result<String> {
        let query = [("partNumber", &*number.to_string()), ("uploadId", upload)];
        let answer = self.noted(
            Use::Store,
            self.ask("PUT", Some(name), &query, &[], Sent::Bytes { from, len, sha256 })
                .and_then(fine),
        )?;
        let tag = answer.headers().get("etag").and_then(|t| t.to_str().ok());
        tag.map(str::to_owned)
            .ok_or_else(|| Fault::Strange("a part gets no tag".into()))
    }

    /// Puts the parts together as `name`, unless something is there by now.
    pub fn finish_parts(&self, name: &str, upload: &str, tags: &[String]) -> Result<Put> {
        let parts: String = tags
            .iter()
            .zip(1..)
            .map(|(tag, n)| format!("<Part><PartNumber>{n}</PartNumber><ETag>{}</ETag></Part>", xml::escape(tag)))
            .collect();
        let body = format!("<CompleteMultipartUpload>{parts}</CompleteMultipartUpload>");
        let more = [("if-none-match", "*".into())];
        self.noted(
            Use::Store,
            self.ask("POST", Some(name), &[("uploadId", upload)], &more, Sent::Text(&body))
                .and_then(made),
        )
    }

    /// Removes the parts of a file that will not be finished.
    pub fn give_up_parts(&self, name: &str, upload: &str) -> Result<()> {
        self.noted(
            Use::Delete,
            self.ask("DELETE", Some(name), &[("uploadId", upload)], &[], Sent::Nothing)
                .and_then(gone),
        )
    }

    /// The files whose parts were begun and never finished, with their ids.
    pub fn unfinished(&self) -> Result<Vec<(String, String)>> {
        let prefix = format!("{}/", self.access.folder);
        let mut found = Vec::new();
        let mut after = (String::new(), String::new());
        loop {
            let mut query = vec![("uploads", ""), ("prefix", &*prefix)];
            if !after.0.is_empty() {
                query.extend([("key-marker", &*after.0), ("upload-id-marker", &*after.1)]);
            }
            let page = self.noted(
                Use::Read,
                self.ask("GET", None, &query, &[], Sent::Nothing)
                    .and_then(fine)
                    .and_then(whole),
            )?;
            for upload in xml::all(&page, "Upload") {
                let (Some(key), Some(id)) = (xml::text(upload, "Key"), xml::text(upload, "UploadId")) else {
                    return Err(Fault::Strange("it lists parts without a name".into()));
                };
                if let Some(name) = key.strip_prefix(&prefix) {
                    found.push((name.to_owned(), id));
                }
            }
            if xml::text(&page, "IsTruncated").as_deref() != Some("true") {
                return Ok(found);
            }
            let next = |name| xml::text(&page, name).unwrap_or_default();
            let next = (next("NextKeyMarker"), next("NextUploadIdMarker"));
            if next == after || next.0.is_empty() {
                return Err(Fault::Strange("a listing does not go on".into()));
            }
            after = next;
        }
    }

    /// The file from byte `from` on. Reading ends in an error when the connection breaks.
    pub fn open(&self, name: &str, from: u64) -> Result<Reader> {
        self.open_piece(name, from, None)
    }

    /// The same, and no more than `most` bytes of it.
    pub(crate) fn open_piece(&self, name: &str, from: u64, most: Option<u64>) -> Result<Reader> {
        let to = most.map(|most| (from + most - 1).to_string()).unwrap_or_default();
        let range = [("range", format!("bytes={from}-{to}"))];
        let whole = from == 0 && most.is_none();
        let more = if whole { &[][..] } else { &range };
        let answer = match self.noted(
            Use::Read,
            self.ask("GET", Some(name), &[], more, Sent::Nothing).and_then(fine),
        ) {
            // An empty file has no first byte to give.
            Err(Fault::Refused { status: 416, .. }) if from == 0 => {
                return Ok(Reader {
                    body: Box::new(io::empty()),
                    left: 0,
                    len: 0,
                    health: None,
                });
            }
            other => other?,
        };
        let header = |name| answer.headers().get(name).and_then(|v| v.to_str().ok());
        let left: Option<u64> = header("content-length").and_then(|l| l.parse().ok());
        let left = left.ok_or_else(|| Fault::Strange("a file has no length".into()))?;
        let len = if whole {
            left
        } else {
            // `bytes 100-199/5000`
            let range: Option<(u64, u64)> = header("content-range").and_then(|r| {
                let (piece, len) = r.strip_prefix("bytes ")?.split_once('/')?;
                Some((piece.split_once('-')?.0.parse().ok()?, len.parse().ok()?))
            });
            match range {
                Some((begins, len)) if answer.status() == 206 && begins == from => len,
                _ => return Err(Fault::Strange("it does not give a piece of a file".into())),
            }
        };
        Ok(Reader {
            body: Box::new(answer.into_body().into_reader()),
            left,
            len,
            health: Some(self.health.clone()),
        })
    }

    /// How long the file is. `None`: it is not there.
    pub fn len(&self, name: &str) -> Result<Option<u64>> {
        let answer = match self.noted(
            Use::Read,
            self.ask("HEAD", Some(name), &[], &[], Sent::Nothing).and_then(fine),
        ) {
            // S3 does not say here whether the file is missing or the whole bucket. It does when
            // it is asked for the file.
            Err(Fault::Missing) => {
                return match self.open_piece(name, 0, Some(1)) {
                    Err(Fault::Missing) => Ok(None),
                    other => other.map(|file| Some(file.len())),
                };
            }
            other => other?,
        };
        let length = answer
            .headers()
            .get("content-length")
            .and_then(|l| l.to_str().ok()?.parse().ok());
        length.map(Some).ok_or_else(|| Fault::Strange("a file has no length".into()))
    }

    /// One that is already gone is no error.
    pub fn delete(&self, name: &str) -> Result<()> {
        self.noted(
            Use::Delete,
            self.ask("DELETE", Some(name), &[], &[], Sent::Nothing).and_then(gone),
        )
    }

    /// Every file under the folder `under`, or all, with its length. What was made or removed a
    /// moment ago may be told wrong: some storages list late.
    pub fn list(&self, under: Option<&str>) -> impl Iterator<Item = Result<(String, u64)>> + use<> {
        let this = self.clone();
        let folder = format!("{}/", self.access.folder);
        let prefix = under.map_or(folder.clone(), |under| format!("{folder}{under}/"));
        let mut page = Vec::new().into_iter();
        // The mark of the next page: none before the first, and `Err` after the last.
        let mut next = Ok(None::<String>);
        std::iter::from_fn(move || {
            loop {
                if let Some(entry) = page.next() {
                    return Some(Ok(entry));
                }
                let mark = std::mem::replace(&mut next, Err(())).ok()?;
                match this.list_page(&folder, &prefix, None, mark.as_deref()) {
                    Err(fault) => return Some(Err(fault)),
                    Ok((entries, _, mark)) => {
                        page = entries.into_iter();
                        next = mark.map(Some).ok_or(());
                    }
                }
            }
        })
    }

    /// What lies directly in the folder: each file, and each folder with a `/` at its end. A storage
    /// that knows no such question names every file instead, which takes longer.
    pub fn list_top(&self) -> Result<BTreeSet<String>> {
        let folder = format!("{}/", self.access.folder);
        let (mut found, mut mark) = (BTreeSet::new(), None);
        loop {
            let (files, folders, next) = self.list_page(&folder, &folder, Some("/"), mark.as_deref())?;
            let files = files.into_iter().map(|(name, _)| match name.split_once('/') {
                Some((first, _)) => format!("{first}/"),
                None => name,
            });
            found.extend(files.chain(folders));
            match next {
                Some(next) => mark = Some(next),
                None => return Ok(found),
            }
        }
    }

    /// The files, the folders if they are asked for by what ends their names, and the mark of the
    /// next page.
    #[allow(clippy::type_complexity, reason = "a page, used in two places")]
    fn list_page(
        &self,
        folder: &str,
        prefix: &str,
        delimiter: Option<&str>,
        mark: Option<&str>,
    ) -> Result<(Vec<(String, u64)>, Vec<String>, Option<String>)> {
        let mut query = vec![("list-type", "2"), ("prefix", prefix)];
        query.extend(delimiter.map(|d| ("delimiter", d)));
        query.extend(mark.map(|m| ("continuation-token", m)));
        let page = self.noted(
            Use::Read,
            self.ask("GET", None, &query, &[], Sent::Nothing)
                .and_then(fine)
                .and_then(whole),
        )?;
        let entry = |text: &str| {
            let name = xml::text(text, "Key")?.strip_prefix(folder)?.to_owned();
            Some((name, xml::text(text, "Size")?.parse().ok()?))
        };
        let entries: Option<Vec<_>> = xml::all(&page, "Contents").into_iter().map(entry).collect();
        let entries = entries.ok_or_else(|| Fault::Strange("it lists files without a name or a length".into()))?;
        let name = |text: &str| Some(xml::text(text, "Prefix")?.strip_prefix(folder)?.to_owned());
        let folders: Option<Vec<_>> = xml::all(&page, "CommonPrefixes").into_iter().map(name).collect();
        let folders = folders.ok_or_else(|| Fault::Strange("it lists folders without a name".into()))?;
        if xml::text(&page, "IsTruncated").as_deref() != Some("true") {
            return match page.contains("<ListBucketResult") {
                true => Ok((entries, folders, None)),
                false => Err(Fault::Strange("it gives no listing".into())),
            };
        }
        let next = xml::text(&page, "NextContinuationToken").filter(|n| Some(&**n) != mark);
        match next {
            Some(next) => Ok((entries, folders, Some(next))),
            None => Err(Fault::Strange("a listing does not go on".into())),
        }
    }
}

/// A file as it comes from the storage.
pub struct Reader {
    body: Box<dyn Read + Send>,
    left: u64,
    len: u64,
    /// Told when it breaks off.
    health: Option<Arc<Health>>,
}

impl Reader {
    /// How many bytes are still to come.
    pub fn left(&self) -> u64 {
        self.left
    }

    /// How long the whole file is.
    pub(crate) fn len(&self) -> u64 {
        self.len
    }
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = match self.body.read(buf) {
            Ok(0) if self.left > 0 && !buf.is_empty() => Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the storage broke off in the middle of a file",
            )),
            read => read,
        };
        match &read {
            Ok(n) => self.left = self.left.saturating_sub(*n as u64),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => {
                if let Some(health) = &self.health {
                    health.note::<()>(Use::Read, &Err(Fault::Unreachable(e.to_string())));
                }
            }
        }
        read
    }
}

/// The SHA-256 of `len` bytes of `file` from `from` on.
fn digest(file: &mut (impl Read + Seek), from: u64, len: u64) -> Result<String> {
    file.seek(SeekFrom::Start(from)).map_err(Fault::Local)?;
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0; 256 << 10];
    let mut part = file.take(len);
    let mut read = 0;
    loop {
        match part.read(&mut buf) {
            Ok(0) if read == len => return Ok(hex(context.finish().as_ref())),
            Ok(0) => return Err(Fault::Local(io::ErrorKind::UnexpectedEof.into())),
            Ok(n) => {
                context.update(&buf[..n]);
                read += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Fault::Local(e)),
        }
    }
}

/// What an error of the connection is told as.
fn told(error: &ureq::Error) -> String {
    match error {
        ureq::Error::Timeout(_) => "it stopped answering".into(),
        ureq::Error::HostNotFound => "its name is not known".into(),
        ureq::Error::ConnectionFailed => "it takes no connection".into(),
        ureq::Error::Io(e) => e.to_string(),
        other => other.to_string(),
    }
}

/// An answer that is no file, as text.
fn whole(answer: Response<Body>) -> Result<String> {
    let mut text = Vec::new();
    let read = answer.into_body().into_reader().take(MAX_ANSWER).read_to_end(&mut text);
    read.map_err(|e| Fault::Unreachable(e.to_string()))?;
    String::from_utf8(text).map_err(|_| Fault::Strange("its answer is no text".into()))
}

/// Passes a good answer on, and tells what another one means.
fn fine(answer: Response<Body>) -> Result<Response<Body>> {
    let status = answer.status().as_u16();
    if (200..300).contains(&status) {
        return Ok(answer);
    }
    let xml = whole(answer).unwrap_or_default();
    Err(meaning(status, &xml))
}

fn meaning(status: u16, xml: &str) -> Fault {
    let told = |name| xml::text(xml, name).unwrap_or_default();
    let (code, message) = (told("Code"), told("Message"));
    match status {
        404 if code != "NoSuchBucket" => Fault::Missing,
        408 | 409 | 429 | 500 | 502..=506 | 508..=599 => {
            Fault::Unreachable(format!("it answers {status}{}", said(&code, &message)))
        }
        _ => Fault::Refused { status, code, message },
    }
}

fn gone(answer: Response<Body>) -> Result<()> {
    match fine(answer) {
        Err(Fault::Missing) | Ok(_) => Ok(()),
        Err(fault) => Err(fault),
    }
}

/// The answer to a request to create something where nothing is.
fn made(answer: Response<Body>) -> Result<Put> {
    if answer.status() == 412 {
        return Ok(Put::AlreadyThere);
    }
    // Putting parts together begins its answer before it is done, so one of 200 can hold an error.
    let xml = whole(fine(answer)?)?;
    if xml.contains("<Error>") {
        return match meaning(500, &xml) {
            _ if xml::text(&xml, "Code").as_deref() == Some("PreconditionFailed") => Ok(Put::AlreadyThere),
            fault => Err(fault),
        };
    }
    Ok(Put::Made)
}

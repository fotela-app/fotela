//! The upload routes: a file sent as the whole body of one request, continued
//! with `PATCH` when the connection drops (design doc §30).
//!
//! A client that disconnects makes axum drop the handler's future, so what
//! reads the body does not live in it: each request that carries bytes
//! spawns a task that owns the body and the upload's file, and the handler
//! only waits for its result. A later request for the same upload stops the
//! task first and waits for it, so one upload is never written by two.
//!
//! Handlers write only through the [`Desk`](fotela_core::upload::Desk)
//! (bytes and state in staging) and the writer (`complete_upload`).

use crate::auth::{Guest, Identity};
use crate::interim::Peer;
use crate::login::{client_addr, too_many};
use crate::serve::{App, Door, Failure, Message, Path, blocking, code, fail_stop};
use axum::Extension;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use fotela_core::upload::{GuestMark, GuestRefusal, Promised, SweepReport, UploadId, UploadOutcome, UploadState, UploadWrite};
use fotela_core::{Error, Tuning};
use fotela_protocol::{ContentHash, LibraryId, Op};
use futures_util::StreamExt;
use futures_util::future::{Either, select};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot, watch};

/// The most one upload may be: 100 GiB.
const UPLOAD_LIMIT: u64 = 107_374_182_400;
/// Bytes between two flushes to stable storage, each recorded in the state.
const FLUSH_EVERY: u64 = 16 << 20;
/// Requests receiving bytes at once, server-wide.
const AT_ONCE: usize = 8;
/// The most one blocking write takes.
const PIECE: usize = 1 << 20;
/// What a file's name must end in for a guest's upload to be taken: the types the importer
/// knows (`fotela_media::sniff`, which decides by content) under the extensions they go by.
const GUEST_EXTENSIONS: [&str; 20] = [
    "jpg", "jpeg", "jpe", "png", "gif", "webp", "heic", "heif", "hif", "avif", "dng", "mp4", "mov", "m4v", "mkv", "webm", "avi",
    "3gp", "3g2", "mts",
];
/// How long the files an address made count against its hour.
const HOUR_MS: i64 = 3_600_000;
/// What a guest is told to wait when the address has too many uploads open.
const OPEN_RETRY_MS: u64 = 5_000;
/// The header that carries a guest's name, percent-encoded as `Fotela-Name` is.
const GUEST_NAME: &str = "fotela-guest-name";

/// The uploads being received now, and the places left.
pub(crate) struct Receiving {
    places: Arc<Semaphore>,
    active: Mutex<HashMap<UploadId, Stopper>>,
    /// What each address of a guest has open now and made in the last hour; an address with
    /// neither is not kept.
    addresses: Mutex<HashMap<IpAddr, Address>>,
    /// The same for the share address, which has limits of its own.
    share_addresses: Mutex<HashMap<IpAddr, Address>>,
    /// The guest limits, as the instance was tuned.
    tuning: Tuning,
    /// Held by a guest's request from the judgement of the room to the upload's state being
    /// staged, so that requests sent together are judged one after another, each seeing the last.
    begin: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Address {
    open: u64,
    /// When each upload it began in the last hour was begun, oldest first.
    made: VecDeque<i64>,
}

/// The place of one guest request at its address, kept until the task that receives its body
/// has ended.
struct AtOnce {
    app: Arc<App>,
    door: Door,
    addr: IpAddr,
}

impl Drop for AtOnce {
    fn drop(&mut self) {
        let mut addresses = self
            .app
            .receiving
            .addresses(self.door)
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(address) = addresses.get_mut(&self.addr) {
            address.open = address.open.saturating_sub(1);
        }
        forget_idle(&mut addresses, now_ms());
    }
}

/// Drop the addresses that have nothing open and made nothing in the last hour.
fn forget_idle(addresses: &mut HashMap<IpAddr, Address>, now: i64) {
    addresses.retain(|_, a| {
        while a.made.front().is_some_and(|at| now - at >= HOUR_MS) {
            a.made.pop_front();
        }
        a.open > 0 || !a.made.is_empty()
    });
}

/// The most a guest's files an address may begin in an hour, and have open at once, as the
/// request that would pass either is answered: how many milliseconds to wait.
/// The address a guest's limits count by: an IPv6 address by its /64, which one household (or
/// one person) is given whole and can change within at will; an IPv4 one as it is.
pub(crate) fn guest_address(addr: IpAddr) -> IpAddr {
    match addr {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let s = v6.segments();
                IpAddr::V6(std::net::Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
            }
        },
        v4 => v4,
    }
}

fn guest_place(app: &Arc<App>, door: Door, addr: IpAddr, begins: bool) -> Result<AtOnce, u64> {
    let addr = guest_address(addr);
    let (at_once, per_hour) = (
        app.receiving.tuning.guest_uploads_at_once,
        app.receiving.tuning.guest_files_per_hour,
    );
    let now = now_ms();
    let mut addresses = app.receiving.addresses(door).lock().unwrap_or_else(|p| p.into_inner());
    forget_idle(&mut addresses, now);
    let address = addresses.entry(addr).or_default();
    if address.open >= at_once {
        return Err(OPEN_RETRY_MS);
    }
    if begins {
        if address.made.len() as u64 >= per_hour {
            let oldest = address.made.front().copied().unwrap_or(now);
            return Err((HOUR_MS - (now - oldest)).max(1_000) as u64);
        }
        address.made.push_back(now);
    }
    address.open += 1;
    Ok(AtOnce {
        app: app.clone(),
        door,
        addr,
    })
}

/// What a later request uses to stop the task receiving an upload.
struct Stopper {
    stop: Arc<watch::Sender<bool>>,
    done: watch::Receiver<bool>,
}

impl Receiving {
    /// The guest limits of the address the request came to.
    fn addresses(&self, door: Door) -> &Mutex<HashMap<IpAddr, Address>> {
        match door {
            Door::Main => &self.addresses,
            Door::Share => &self.share_addresses,
        }
    }

    pub(crate) fn new(tuning: &Tuning) -> Self {
        Receiving {
            places: Arc::new(Semaphore::new(AT_ONCE)),
            active: Mutex::new(HashMap::new()),
            addresses: Mutex::new(HashMap::new()),
            share_addresses: Mutex::new(HashMap::new()),
            tuning: tuning.clone(),
            begin: tokio::sync::Mutex::new(()),
        }
    }

    /// Stop the task receiving `id`, if there is one, and wait until it has
    /// recorded its offset.
    async fn stop(&self, id: &UploadId) {
        let found = {
            let active = self.active.lock().unwrap_or_else(|p| p.into_inner());
            active.get(id).map(|s| (s.stop.clone(), s.done.clone()))
        };
        if let Some((stop, mut done)) = found {
            stop.send_replace(true);
            let _ = done.wait_for(|finished| *finished).await;
        }
    }
}

/// The right to receive into one upload: a place and the entry in the map.
/// Dropping it frees both and tells whoever waits.
struct Claim {
    app: Arc<App>,
    id: UploadId,
    stop: watch::Receiver<bool>,
    done: watch::Sender<bool>,
    _permit: OwnedSemaphorePermit,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut active = self.app.receiving.active.lock().unwrap_or_else(|p| p.into_inner());
        active.remove(&self.id);
        drop(active);
        self.done.send_replace(true);
    }
}

/// Stop whatever receives `id`, then take its place.
async fn claim(app: &Arc<App>, id: &UploadId) -> Result<Claim, Failure> {
    for _ in 0..4 {
        app.receiving.stop(id).await;
        let Ok(permit) = app.receiving.places.clone().try_acquire_owned() else {
            return Err(Failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "too many uploads are being received; try again shortly".into(),
            ));
        };
        let mut active = app.receiving.active.lock().unwrap_or_else(|p| p.into_inner());
        if active.contains_key(id) {
            continue;
        }
        let (stop_tx, stop) = watch::channel(false);
        let (done, done_rx) = watch::channel(false);
        active.insert(
            id.clone(),
            Stopper {
                stop: Arc::new(stop_tx),
                done: done_rx,
            },
        );
        return Ok(Claim {
            app: app.clone(),
            id: id.clone(),
            stop,
            done,
            _permit: permit,
        });
    }
    Err(Failure(
        StatusCode::CONFLICT,
        Message::coded(code::UPLOAD_IN_USE, "another request is using this upload"),
    ))
}

/// How a receiving task ended.
enum Ended {
    /// The whole body arrived.
    Finished,
    /// The connection ended or failed before the whole body arrived.
    Cut,
    /// A later request for the same upload took over.
    Stopped,
    /// The body was longer than its `Content-Length`.
    Overrun,
    /// The server could not write it.
    Failed(String),
}

struct Received {
    state: UploadState,
    ended: Ended,
}

/// What a receiving task is given.
struct Job {
    claim: Claim,
    lib: LibraryId,
    state: UploadState,
    writer: Box<dyn UploadWrite>,
    body: Body,
    content_length: u64,
    ends_file: bool,
    /// A guest's place at its address, held until the body has been received.
    at_once: Option<AtOnce>,
    promised: Arc<Promised>,
}

/// Room for a file of `bytes` among the originals that wait for their storage. While there is none
/// the answer is 503 without a `Fotela-Outcome`: the phone keeps the photo and asks again.
async fn promise(app: &Arc<App>, lib: &LibraryId, bytes: u64) -> Result<Arc<Promised>, Failure> {
    let lib = lib.clone();
    blocking(app, move |v| v.promise(&lib, bytes)).await.map(Arc::new)
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

async fn write_piece(writer: &mut Option<Box<dyn UploadWrite>>, piece: Bytes) -> Result<(), String> {
    let mut w = writer.take().ok_or("the upload's file is lost")?;
    match tokio::task::spawn_blocking(move || {
        let r = std::io::Write::write_all(&mut w, &piece);
        (w, r)
    })
    .await
    {
        Ok((w, r)) => {
            *writer = Some(w);
            r.map_err(|e| e.to_string())
        }
        Err(_) => Err("a write was abandoned".into()),
    }
}

async fn sync_writer(writer: &mut Option<Box<dyn UploadWrite>>) -> Result<u64, String> {
    let mut w = writer.take().ok_or("the upload's file is lost")?;
    match tokio::task::spawn_blocking(move || {
        let r = w.sync();
        (w, r)
    })
    .await
    {
        Ok((w, r)) => {
            *writer = Some(w);
            r.map_err(|e| e.to_string())
        }
        Err(_) => Err("a flush was abandoned".into()),
    }
}

async fn record(app: &App, id: &UploadId, lib: &LibraryId, state: &UploadState) -> Result<(), String> {
    let desk = app.uploads();
    let (lib, id, state) = (lib.clone(), id.clone(), state.clone());
    match tokio::task::spawn_blocking(move || desk.put_state(&lib, &id, &state)).await {
        Ok(Ok(())) => {
            fotela_core::failpoint::hit("upload.recorded");
            Ok(())
        }
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("recording the state was abandoned".into()),
    }
}

/// Read the body into the upload's file until it ends or is stopped.
async fn receive(job: Job) -> (Received, Claim) {
    let Job {
        mut claim,
        lib,
        mut state,
        writer,
        body,
        content_length,
        ends_file,
        at_once: _at_once,
        promised: _promised,
    } = job;
    let start = state.offset;
    let mut writer = Some(writer);
    let mut stream = body.into_data_stream();
    let (mut received, mut unflushed) = (0u64, 0u64);
    let mut ended = Ended::Finished;
    loop {
        let next = Box::pin(stream.next());
        let stopped = Box::pin(async {
            let _ = claim.stop.wait_for(|stop| *stop).await;
        });
        match select(next, stopped).await {
            Either::Left((None, _)) => break,
            Either::Left((Some(Err(_)), _)) => {
                ended = Ended::Cut;
                break;
            }
            Either::Left((Some(Ok(bytes)), _)) => {
                if received + bytes.len() as u64 > content_length {
                    ended = Ended::Overrun;
                    break;
                }
                let mut from = 0;
                while from < bytes.len() {
                    let to = (from + PIECE).min(bytes.len());
                    if let Err(e) = write_piece(&mut writer, bytes.slice(from..to)).await {
                        ended = Ended::Failed(e);
                        break;
                    }
                    from = to;
                }
                if matches!(ended, Ended::Failed(_)) {
                    break;
                }
                received += bytes.len() as u64;
                unflushed += bytes.len() as u64;
                if unflushed >= FLUSH_EVERY {
                    unflushed = 0;
                    match sync_writer(&mut writer).await {
                        Ok(len) => {
                            state.offset = len;
                            state.updated_ms = now_ms();
                            if let Err(e) = record(&claim.app, &claim.id, &lib, &state).await {
                                ended = Ended::Failed(e);
                                break;
                            }
                        }
                        Err(e) => {
                            ended = Ended::Failed(e);
                            break;
                        }
                    }
                }
            }
            Either::Right(_) => {
                ended = Ended::Stopped;
                break;
            }
        }
    }
    if matches!(ended, Ended::Finished) && received != content_length {
        ended = Ended::Cut;
    }
    // On every end: what is on disk is what the client may continue from.
    match sync_writer(&mut writer).await {
        Ok(len) => {
            state.offset = len;
            state.updated_ms = now_ms();
            if matches!(ended, Ended::Finished) && ends_file {
                let whole = state.length.unwrap_or(start + content_length);
                if len == whole {
                    state.length = Some(whole);
                    state.complete = true;
                }
            }
            if let Err(e) = record(&claim.app, &claim.id, &lib, &state).await {
                ended = Ended::Failed(e);
            }
        }
        Err(e) => ended = Ended::Failed(e),
    }
    // The file is closed before anyone waiting for this task goes on.
    drop(writer);
    (Received { state, ended }, claim)
}

/// Run the receiving task and wait for what it reports.
async fn run_job(job: Job) -> Option<Received> {
    let (reply, result) = oneshot::channel();
    tokio::spawn(async move {
        let (received, claim) = receive(job).await;
        // Out of the map and the place freed, then reported.
        drop(claim);
        let _ = reply.send(received);
    });
    result.await.ok()
}

fn abandoned() -> Failure {
    Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())
}

fn bad(message: impl Into<String>) -> Failure {
    let text: String = message.into();
    Failure(StatusCode::BAD_REQUEST, text.into())
}

/// A failure as an answer; a busy server says when to come back.
fn respond(failure: Failure) -> Response {
    let busy = failure.0 == StatusCode::SERVICE_UNAVAILABLE;
    let mut response = failure.into_response();
    if busy {
        // Unless the failure has said it: look only takes longer.
        (response.headers_mut())
            .entry(header::RETRY_AFTER)
            .or_insert(HeaderValue::from_static("30"));
    }
    response
}

fn value(text: &str) -> HeaderValue {
    HeaderValue::from_str(text).unwrap_or_else(|_| HeaderValue::from_static(""))
}

/// The text of the header `name` when it is there once.
fn text<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, Failure> {
    let mut all = headers.get_all(name).iter();
    match (all.next(), all.next()) {
        (None, _) => Ok(None),
        (Some(v), None) => v.to_str().map(Some).map_err(|_| bad(format!("{name} is not plain text"))),
        _ => Err(bad(format!("{name} is there more than once"))),
    }
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let pair = text.get(i + 1..i + 3)?;
            if !pair.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(pair, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn file_name(headers: &HeaderMap) -> Result<String, Failure> {
    let raw = text(headers, "fotela-name")?.ok_or_else(|| bad("Fotela-Name is missing"))?;
    let name = percent_decode(raw).ok_or_else(|| bad("Fotela-Name is not percent-encoded UTF-8"))?;
    if name.is_empty() || name.len() > 255 || name.contains(['/', '\\']) || name.chars().any(char::is_control) {
        return Err(bad("Fotela-Name must be 1 to 255 bytes with no / \\ or control character"));
    }
    Ok(name)
}

/// Whether a file named `name` may be sent by a guest: it ends in an extension the importer's
/// types go by.
pub(crate) fn guest_may_send(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && GUEST_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// The name a guest gives with a file: `Fotela-Guest-Name`, percent-encoded UTF-8, which stays in
/// the journal for good, so it is the journal's own rule (1 to 64 characters, none a control).
pub(crate) fn guest_name(headers: &HeaderMap) -> Result<String, Failure> {
    let raw = text(headers, GUEST_NAME)?.ok_or_else(|| bad("Fotela-Guest-Name is missing"))?;
    let name = percent_decode(raw).ok_or_else(|| bad("Fotela-Guest-Name is not percent-encoded UTF-8"))?;
    if !crate::guest::plain_guest_name(&name) {
        return Err(bad("Fotela-Guest-Name must be 1 to 64 characters with no control character"));
    }
    Ok(name)
}

/// The group key and the number of parts.
fn group(headers: &HeaderMap) -> Result<(Option<String>, u8), Failure> {
    let key = text(headers, "fotela-group")?;
    let parts = text(headers, "fotela-parts")?;
    match (key, parts) {
        (None, None) => Ok((None, 1)),
        (None, Some(_)) => Err(bad("Fotela-Parts needs Fotela-Group")),
        (Some(key), parts) => {
            let ok = (1..=64).contains(&key.len())
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
            if !ok {
                return Err(bad("Fotela-Group must be 1 to 64 of A-Z a-z 0-9 . _ -"));
            }
            if parts != Some("2") {
                return Err(bad("Fotela-Parts must be 2 with a Fotela-Group"));
            }
            Ok((Some(key.to_owned()), 2))
        }
    }
}

fn content_length(headers: &HeaderMap) -> Result<u64, Failure> {
    if headers.contains_key(header::TRANSFER_ENCODING) {
        return Err(Failure(StatusCode::LENGTH_REQUIRED, "send a Content-Length".into()));
    }
    let raw =
        text(headers, "content-length")?.ok_or_else(|| Failure(StatusCode::LENGTH_REQUIRED, "send a Content-Length".into()))?;
    raw.trim().parse().map_err(|_| bad("Content-Length is not a number"))
}

fn flag(headers: &HeaderMap, name: &str) -> Result<Option<bool>, Failure> {
    match text(headers, name)?.map(str::trim) {
        None => Ok(None),
        Some("?1") => Ok(Some(true)),
        Some("?0") => Ok(Some(false)),
        Some(_) => Err(bad(format!("{name} is ?0 or ?1"))),
    }
}

/// Does this request end the file?
fn ends_file(headers: &HeaderMap) -> Result<bool, Failure> {
    let complete = flag(headers, "upload-complete")?;
    let incomplete = flag(headers, "upload-incomplete")?;
    Ok(complete != Some(false) && incomplete != Some(true))
}

fn number(headers: &HeaderMap, name: &str) -> Result<Option<u64>, Failure> {
    match text(headers, name)? {
        None => Ok(None),
        Some(raw) => raw
            .trim()
            .parse()
            .map(Some)
            .map_err(|_| bad(format!("{name} is not a number"))),
    }
}

/// `scheme://host[:port]/api/v1/uploads/<id>` (a guest's: `/c/uploads/<id>`), with the origin
/// this server takes changes from whose host is the request's `Host`.
fn upload_url(app: &App, headers: &HeaderMap, id: &UploadId, guest: bool) -> String {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let base = (app.reach().origins.iter())
        .find(|o| o.split_once("://").is_some_and(|(_, h)| h.eq_ignore_ascii_case(host)))
        .cloned()
        .unwrap_or_else(|| format!("http://{host}"));
    if guest {
        format!("{base}/c/uploads/{id}")
    } else {
        format!("{base}/api/v1/uploads/{id}")
    }
}

fn slug_of(app: &App, lib: &LibraryId) -> String {
    app.auth
        .libraries()
        .iter()
        .find(|l| &l.library_id == lib)
        .map(|l| l.slug.as_str().to_owned())
        .unwrap_or_else(|| lib.as_str().to_owned())
}

fn who(identity: &Option<Extension<Identity>>, guest: &Option<Extension<Guest>>) -> Option<String> {
    match (identity, guest) {
        (Some(Extension(Identity::Account(a))), _) => Some(a.account_id.as_str().to_owned()),
        // The link, never what a guest holds.
        (_, Some(Extension(g))) => Some(format!("link:{}", g.link_id)),
        _ => None,
    }
}

/// What a final answer says.
struct Answer {
    status: StatusCode,
    /// The word in `Fotela-Outcome`, when there is one.
    header: Option<&'static str>,
    /// The word in the JSON body.
    outcome: &'static str,
    asset: Option<String>,
    location: Option<String>,
    offset: Option<u64>,
    /// For an answer of 400 or more: its code and its sentence, as every error answer has.
    refused: Option<(&'static str, String)>,
}

impl Answer {
    fn into_response(self) -> Response {
        // What is not known is left out, never written as `null` (the app contract).
        let mut body = serde_json::json!({ "outcome": self.outcome });
        if let Some(asset) = &self.asset {
            body["asset_id"] = asset.as_str().into();
        }
        if let Some(location) = &self.location {
            body["location"] = location.as_str().into();
        }
        if let Some(offset) = self.offset {
            body["offset"] = offset.into();
        }
        if let Some((code, sentence)) = &self.refused {
            body["error"] = sentence.as_str().into();
            body["code"] = (*code).into();
        }
        let mut response = (self.status, [(header::CACHE_CONTROL, "no-store")], axum::Json(body)).into_response();
        let headers = response.headers_mut();
        let mut put = |name: &'static str, v: &str| {
            headers.insert(HeaderName::from_static(name), value(v));
        };
        if let Some(word) = self.header {
            put("fotela-outcome", word);
        }
        if let Some((code, _)) = &self.refused {
            put("fotela-code", code);
        }
        if let Some(asset) = &self.asset {
            put("fotela-asset", asset);
        }
        if let Some(location) = &self.location {
            put("location", location);
        }
        if let Some(offset) = self.offset {
            put("upload-offset", &offset.to_string());
        }
        response
    }
}

/// `slug` as [`App::log_name`] gives it.
fn log(id: &UploadId, slug: &str, outcome: &str, offset: u64, who: &Option<String>) {
    let who = who.as_deref().unwrap_or("no account");
    eprintln!("upload {id} {slug}: {outcome}, {offset} bytes, {who}");
}

/// The upload's last byte is on disk: import it, and say what became of it.
async fn complete(app: &Arc<App>, lib: &LibraryId, id: &UploadId) -> Result<UploadOutcome, Failure> {
    let writer = app.writer.clone();
    let (lib, id) = (lib.clone(), id.clone());
    match tokio::task::spawn_blocking(move || writer.run(move |inst| inst.complete_upload(&lib, &id))).await {
        Ok(Ok(outcome)) => Ok(outcome),
        Ok(Err(Error::Rejected(message))) => Err(bad(message)),
        Ok(Err(e)) => Err(fail_stop(app, &e)),
        Err(_) => Err(abandoned()),
    }
}

/// What the request that was received said about itself.
struct Sent {
    post: bool,
    ends: bool,
    location: String,
    who: Option<String>,
}

/// What the receiving task reported, as the answer to the request.
async fn finish(app: &Arc<App>, lib: &LibraryId, id: &UploadId, sent: Sent, received: Option<Received>) -> Response {
    let Sent {
        post,
        ends,
        location,
        who,
    } = sent;
    let slug = app.log_name(&slug_of(app, lib));
    let Some(Received { state, ended }) = received else {
        return respond(abandoned());
    };
    let offset = state.offset;
    let guest = state.guest.is_some();
    match ended {
        Ended::Failed(e) => {
            eprintln!("upload {id} {slug}: cannot be written: {e}");
            log(id, &slug, "failed", offset, &who);
            respond(Failure(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the server could not store the upload".into(),
            ))
        }
        // The client is gone: its offset is recorded, nobody reads this.
        Ended::Cut => {
            log(id, &slug, "cut", offset, &who);
            respond(bad("the body ended early"))
        }
        Ended::Stopped => {
            log(id, &slug, "taken over", offset, &who);
            Answer {
                status: StatusCode::CONFLICT,
                header: None,
                outcome: "taken-over",
                asset: None,
                location: Some(location),
                offset: Some(offset),
                refused: Some((code::TAKEN_OVER, "another request took this upload over".into())),
            }
            .into_response()
        }
        Ended::Overrun => {
            log(id, &slug, "overrun", offset, &who);
            respond(bad("the body is longer than its Content-Length"))
        }
        Ended::Finished if !ends => {
            log(id, &slug, "received", offset, &who);
            let status = if post { StatusCode::CREATED } else { StatusCode::NO_CONTENT };
            let mut response = status.into_response();
            let headers = response.headers_mut();
            headers.insert(header::LOCATION, value(&location));
            headers.insert(HeaderName::from_static("upload-offset"), value(&offset.to_string()));
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        Ended::Finished if !state.complete => {
            log(id, &slug, "wrong length", offset, &who);
            respond(bad("the upload does not end at the length it was given"))
        }
        Ended::Finished => {
            // The last byte is recorded and the state says complete.
            fotela_core::failpoint::hit("upload.completed");
            let outcome = match complete(app, lib, id).await {
                Ok(outcome) => outcome,
                Err(failure) => return respond(failure),
            };
            let ok = if post { StatusCode::CREATED } else { StatusCode::OK };
            let (status, header, name, asset, refused) = match outcome {
                UploadOutcome::Imported { asset_id } => (ok, Some("imported"), "imported", Some(asset_id), None),
                UploadOutcome::Duplicate { asset_id } => (ok, Some("duplicate"), "duplicate", Some(asset_id), None),
                UploadOutcome::Held => (ok, Some("held"), "held", None, None),
                UploadOutcome::AlreadyThere => (StatusCode::OK, None, "already_there", None, None),
                UploadOutcome::Refused(word) => {
                    // The core's words are the codes the contract names for a link that stopped.
                    let named = [code::LINK_OFF, code::LINK_ENDED, code::LINK_GONE];
                    let word = named.into_iter().find(|c| *c == word).unwrap_or(word);
                    (
                        StatusCode::FORBIDDEN,
                        None,
                        word,
                        None,
                        Some((word, "this link does not take files".to_owned())),
                    )
                }
                UploadOutcome::Skipped(why) => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Some("skipped"),
                    "skipped",
                    None,
                    Some((code::SKIPPED, why)),
                ),
                UploadOutcome::HashMismatch => (
                    StatusCode::BAD_REQUEST,
                    None,
                    "hash-mismatch",
                    None,
                    Some((
                        code::HASH_MISMATCH,
                        "the bytes do not match the stated content hash".to_owned(),
                    )),
                ),
                // The detail may name a path inside the data directory: it
                // goes to the server's log, not to the client.
                UploadOutcome::Failed(why) => {
                    eprintln!("upload {id} {slug}: cannot be imported: {why}");
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        None,
                        "failed",
                        None,
                        Some((
                            code::of_status(StatusCode::INTERNAL_SERVER_ERROR),
                            "the server could not import the upload".to_owned(),
                        )),
                    )
                }
            };
            log(id, &slug, name, offset, &who);
            Answer {
                status,
                header,
                outcome: name,
                // A guest is never told an asset's id.
                asset: if guest { None } else { asset },
                location: Some(location),
                offset: Some(offset),
                refused,
            }
            .into_response()
        }
    }
}

/// `OPTIONS /api/v1/libraries/{slug}/uploads`
pub(crate) async fn preflight() -> Response {
    let mut response = StatusCode::OK.into_response();
    let headers = response.headers_mut();
    headers.insert(HeaderName::from_static("upload-limit"), value(&UPLOAD_LIMIT.to_string()));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// `POST /api/v1/libraries/{slug}/uploads`
pub(crate) async fn create(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    Path(slug): Path<String>,
    identity: Option<Extension<Identity>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    match create_inner(&app, peer, Door::Main, slug, identity, None, headers, body).await {
        Ok(response) => response,
        Err(failure) => respond(failure),
    }
}

/// `POST /c/uploads`: the same, for a guest of a collect link, into the link's library.
pub(crate) async fn create_as_guest(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    Extension(door): Extension<Door>,
    Extension(guest): Extension<Guest>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let slug = slug_of(&app, &guest.library_id);
    match create_inner(&app, peer, door, slug, None, Some(Extension(guest)), headers, body).await {
        Ok(response) => response,
        Err(failure) => respond(failure),
    }
}

/// Content the library holds in its trash comes back when someone sends it again. The asset
/// being gone meanwhile is not a problem; a writer that cannot record stops the server.
async fn restore_if_trashed(
    app: &Arc<App>,
    slug: &str,
    asset_id: &str,
    identity: &Option<Extension<Identity>>,
) -> Result<(), Failure> {
    let actor = match identity {
        Some(Extension(identity)) => identity.actor(),
        None => Identity::Open.actor(),
    };
    let (slug, asset_id) = (slug.to_owned(), asset_id.to_owned());
    let shared = app.clone();
    let done = tokio::task::spawn_blocking(move || {
        let ids = [asset_id];
        if shared.viewer.trashed_among(&slug, &ids)?.is_empty() {
            return Ok(());
        }
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|e| Error::Environment(format!("no random bytes for an op id: {e}")))?;
        let op_id = fotela_protocol::ids::ulid_string(u128::from_be_bytes(random));
        let [asset_id] = ids;
        match shared
            .writer
            .submit(&slug, Op::AssetRestore { assets: vec![asset_id] }, Some(&op_id), &actor)
        {
            Ok(_) | Err(Error::Rejected(_)) => Ok(()),
            Err(e) => Err(e),
        }
    })
    .await
    .map_err(|_| abandoned())?;
    done.map_err(|e| fail_stop(app, &e))
}

#[allow(clippy::too_many_arguments, reason = "the parts of one request, passed on")]
async fn create_inner(
    app: &Arc<App>,
    peer: Peer,
    door: Door,
    slug: String,
    identity: Option<Extension<Identity>>,
    guest: Option<Extension<Guest>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, Failure> {
    let doc = match app.uploads().library(&slug) {
        Ok(Some(doc)) => doc,
        Ok(None) => return Err(Failure(StatusCode::NOT_FOUND, "not found".into())),
        Err(Error::Rejected(message)) => return Err(bad(message)),
        Err(e) => return Err(e.into()),
    };
    let name = file_name(&headers)?;
    // A guest's file is checked in full before any byte is stored.
    let mark = match &guest {
        None => None,
        Some(Extension(g)) => {
            if !guest_may_send(&name) {
                return Err(Failure(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "this link takes photos and videos".into(),
                ));
            }
            Some(GuestMark {
                link_id: g.link_id.clone(),
                guest_id: g.guest_id.clone(),
                name: guest_name(&headers)?,
            })
        }
    };
    let stated_hash = match text(&headers, "fotela-content-hash")? {
        None => None,
        Some(raw) => Some(ContentHash::parse(raw).map_err(|_| bad("Fotela-Content-Hash is not a content hash"))?),
    };
    let (group, parts) = group(&headers)?;
    let length = content_length(&headers)?;
    let ends = ends_file(&headers)?;
    let whole = if ends {
        Some(length)
    } else {
        number(&headers, "upload-length")?
    };
    if length > UPLOAD_LIMIT || whole.is_some_and(|w| w > UPLOAD_LIMIT) {
        return Err(Failure(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("an upload can be at most {UPLOAD_LIMIT} bytes").into(),
        ));
    }
    if let Some(free) = app.uploads().free_space(&doc.library_id)?
        && whole.unwrap_or(length) > free
    {
        return Err(Failure(
            StatusCode::INSUFFICIENT_STORAGE,
            "the server has not room for this file".into(),
        ));
    }
    let promised = promise(app, &doc.library_id, whole.unwrap_or(length)).await?;
    // The body is the file, or the first part of it: never more than the length it says.
    if whole.is_some_and(|w| length > w) {
        return Err(bad("the body is longer than the upload's length"));
    }
    let who = who(&identity, &guest);
    let mut at_once = None;
    let mut judging = None;
    if let Some(Extension(g)) = &guest {
        let (desk, tuning, lib, link) = (
            app.uploads(),
            app.receiving.tuning.clone(),
            doc.library_id.clone(),
            g.link_id.clone(),
        );
        // Its whole length up front: what the link and the disk can take is judged before any
        // byte, and the upload cannot grow past it.
        let Some(whole) = whole else {
            return Err(bad("a guest's upload says its whole length (Upload-Length)"));
        };
        let size = Some(whole);
        judging = Some(app.receiving.begin.lock().await);
        let at = now_ms();
        match blocking(app, move |v| v.guest_room(&desk, &tuning, &lib, &link, size, at)).await? {
            Ok(()) => {}
            Err(GuestRefusal::LowSpace) => {
                return Err(Failure(
                    StatusCode::INSUFFICIENT_STORAGE,
                    GuestRefusal::LowSpace.to_string().into(),
                ));
            }
            Err(refusal) => return Err(Failure(StatusCode::FORBIDDEN, refusal.to_string().into())),
        }
        match guest_place(app, door, client_addr(app, peer.addr, &headers), true) {
            Ok(place) => at_once = Some(place),
            Err(wait_ms) => return Ok(too_many(wait_ms)),
        }
    }

    // A file the library already has: take what is sent, keep none of it. A guest's goes the whole
    // way, so that the library decides (it restores nothing from the trash and names nothing).
    if let (Some(hash), None) = (stated_hash.clone(), &guest) {
        let viewer = app.clone();
        let slug_for = slug.clone();
        let known = tokio::task::spawn_blocking(move || viewer.viewer.asset_with(&slug_for, &hash))
            .await
            .map_err(|_| abandoned())??;
        if let Some(asset_id) = known {
            let mut stream = body.into_data_stream();
            while let Some(piece) = stream.next().await {
                // Only a file that was sent whole takes anything out of the trash.
                piece.map_err(|_| bad("the body ended early"))?;
            }
            restore_if_trashed(app, &slug, &asset_id, &identity).await?;
            log(&UploadId::from_bytes(&[0; 16]), &app.log_name(&slug), "duplicate", 0, &who);
            return Ok(Answer {
                status: StatusCode::OK,
                header: Some("duplicate"),
                outcome: "duplicate",
                asset: Some(asset_id),
                location: None,
                offset: None,
                refused: None,
            }
            .into_response());
        }
    }

    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| {
        eprintln!("error: no random bytes for an upload id: {e}");
        Failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the server could not make an upload id".into(),
        )
    })?;
    let id = UploadId::from_bytes(&bytes);
    let claim = claim(app, &id).await?;
    let now = now_ms();
    let state = UploadState {
        owner: match &guest {
            Some(Extension(g)) => Some(g.owner()),
            None => who.clone(),
        },
        name,
        length: whole,
        stated_hash,
        group,
        parts,
        created_ms: now,
        updated_ms: now,
        offset: 0,
        complete: false,
        hash: None,
        guest: mark,
    };
    let desk = app.uploads();
    let lib = doc.library_id.clone();
    let (made_lib, made_id, made_state) = (lib.clone(), id.clone(), state.clone());
    let writer = tokio::task::spawn_blocking(move || {
        desk.create(&made_lib, &made_id, &made_state)?;
        match desk.open_append(&made_lib, &made_id, 0) {
            Ok(writer) => Ok(writer),
            Err(e) => {
                let _ = desk.remove(&made_lib, &made_id);
                Err(e)
            }
        }
    })
    .await
    .map_err(|_| abandoned())??;
    // Staged: the next guest's request sees it.
    drop(judging);

    let url = upload_url(app, &headers, &id, guest.is_some());
    let mut interim: Vec<(&str, &str)> = vec![("Location", &url)];
    let version = text(&headers, "upload-draft-interop-version").ok().flatten();
    if let Some(version) = version {
        interim.push(("Upload-Draft-Interop-Version", version));
    }
    // Only a client that speaks the resumable-upload protocol (Apple's sends
    // `Upload-Incomplete`) is told it may resume. Others get no `104`: a
    // proxy that does not know it (nginx 1.31 takes an upstream `104` for the
    // final answer, so the real one is lost or, over HTTP/2, the stream is
    // reset) would otherwise break every plain upload.
    let speaks_resumption = ["upload-complete", "upload-incomplete", "upload-draft-interop-version"]
        .iter()
        .any(|name| headers.contains_key(*name));
    if speaks_resumption {
        // A failed interim response costs the client only the early Location.
        let _ = peer.interim.send(104, "Upload Resumption Supported", &interim);
    }

    let received = run_job(Job {
        claim,
        lib: lib.clone(),
        state,
        writer,
        body,
        content_length: length,
        ends_file: ends,
        at_once,
        promised: promised.clone(),
    })
    .await;
    Ok(finish(
        app,
        &lib,
        &id,
        Sent {
            post: true,
            ends,
            location: url,
            who,
        },
        received,
    )
    .await)
}

fn upload_id(raw: &str) -> Result<UploadId, Failure> {
    UploadId::parse(raw).ok_or_else(|| Failure(StatusCode::NOT_FOUND, "not found".into()))
}

/// The upload and its library, once nothing is receiving into it.
async fn find(app: &Arc<App>, id: &UploadId) -> Result<(LibraryId, UploadState), Failure> {
    let desk = app.uploads();
    let id = id.clone();
    tokio::task::spawn_blocking(move || desk.find(&id))
        .await
        .map_err(|_| abandoned())??
        .ok_or_else(|| Failure(StatusCode::NOT_FOUND, "not found".into()))
}

/// `GET`/`HEAD /api/v1/uploads/{id}`
pub(crate) async fn offset(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let result = async {
        let id = upload_id(&id)?;
        app.receiving.stop(&id).await;
        let (_, state) = find(&app, &id).await?;
        let mut response = StatusCode::NO_CONTENT.into_response();
        let headers = response.headers_mut();
        headers.insert(HeaderName::from_static("upload-offset"), value(&state.offset.to_string()));
        headers.insert(
            HeaderName::from_static("upload-complete"),
            HeaderValue::from_static(if state.complete { "?1" } else { "?0" }),
        );
        if let Some(length) = state.length {
            headers.insert(HeaderName::from_static("upload-length"), value(&length.to_string()));
        }
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        Ok(response)
    };
    result.await.unwrap_or_else(respond)
}

/// `PATCH /api/v1/uploads/{id}`
#[allow(clippy::too_many_arguments, reason = "an axum handler: one argument per part it takes")]
pub(crate) async fn append(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    Extension(door): Extension<Door>,
    Path(id): Path<String>,
    identity: Option<Extension<Identity>>,
    guest: Option<Extension<Guest>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    match append_inner(&app, peer, door, &id, identity, guest, headers, body).await {
        Ok(response) => response,
        Err(failure) => respond(failure),
    }
}

#[allow(clippy::too_many_arguments, reason = "the parts of one request, passed on")]
async fn append_inner(
    app: &Arc<App>,
    peer: Peer,
    door: Door,
    id: &str,
    identity: Option<Extension<Identity>>,
    guest: Option<Extension<Guest>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, Failure> {
    let id = upload_id(id)?;
    let length = content_length(&headers)?;
    let at = number(&headers, "upload-offset")?.ok_or_else(|| bad("Upload-Offset is missing"))?;
    if let Some(kind) = text(&headers, "content-type")?
        && !kind.trim().eq_ignore_ascii_case("application/partial-upload")
    {
        return Err(Failure(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "the Content-Type of a patch is application/partial-upload".into(),
        ));
    }
    let ends = ends_file(&headers)?;
    let at_once = match &guest {
        None => None,
        Some(_) => match guest_place(app, door, client_addr(app, peer.addr, &headers), false) {
            Ok(place) => Some(place),
            Err(wait_ms) => return Ok(too_many(wait_ms)),
        },
    };
    let claim = claim(app, &id).await?;
    let (lib, state) = find(app, &id).await?;
    // A guest's upload left without a byte for long is over: taken up again, it would pass the
    // limits it was judged by when it began. The sweep removes it.
    if fotela_core::upload::guest_upload_over(&state, &app.receiving.tuning, now_ms()) {
        return Err(Failure(StatusCode::NOT_FOUND, "not found".into()));
    }
    if state.complete {
        return Err(Failure(
            StatusCode::CONFLICT,
            Message::coded(code::UPLOAD_COMPLETE, "the upload is complete"),
        ));
    }
    if at != state.offset {
        let mut response = Failure(
            StatusCode::CONFLICT,
            Message::coded(code::UPLOAD_OFFSET, "the upload is at another offset"),
        )
        .into_response();
        response
            .headers_mut()
            .insert(HeaderName::from_static("upload-offset"), value(&state.offset.to_string()));
        return Ok(response);
    }
    if state.offset.saturating_add(length) > UPLOAD_LIMIT {
        return Err(Failure(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("an upload can be at most {UPLOAD_LIMIT} bytes").into(),
        ));
    }
    // Past the length it was given, it could never be complete.
    if state.length.is_some_and(|whole| state.offset.saturating_add(length) > whole) {
        return Err(bad("the patch goes past the upload's length"));
    }
    if let Some(free) = app.uploads().free_space(&lib)?
        && length > free
    {
        return Err(Failure(
            StatusCode::INSUFFICIENT_STORAGE,
            "the server has not room for this file".into(),
        ));
    }
    let promised = promise(app, &lib, state.length.unwrap_or(state.offset + length)).await?;
    let desk = app.uploads();
    let (open_lib, open_id, start) = (lib.clone(), id.clone(), state.offset);
    let writer = tokio::task::spawn_blocking(move || desk.open_append(&open_lib, &open_id, start))
        .await
        .map_err(|_| abandoned())??;
    let url = upload_url(app, &headers, &id, guest.is_some());
    let who = who(&identity, &guest);
    let received = run_job(Job {
        claim,
        lib: lib.clone(),
        state,
        writer,
        body,
        content_length: length,
        ends_file: ends,
        at_once,
        promised: promised.clone(),
    })
    .await;
    Ok(finish(
        app,
        &lib,
        &id,
        Sent {
            post: false,
            ends,
            location: url,
            who,
        },
        received,
    )
    .await)
}

/// `DELETE /api/v1/uploads/{id}`
pub(crate) async fn cancel(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let result = async {
        let id = upload_id(&id)?;
        app.receiving.stop(&id).await;
        let (lib, _) = find(&app, &id).await?;
        let desk = app.uploads();
        let removed = id.clone();
        tokio::task::spawn_blocking(move || desk.remove(&lib, &removed))
            .await
            .map_err(|_| abandoned())??;
        Ok(StatusCode::NO_CONTENT.into_response())
    };
    result.await.unwrap_or_else(respond)
}

/// What a sweep did, on stderr, when it did anything.
pub(crate) fn say_sweep(report: &SweepReport) {
    let SweepReport {
        imported,
        alone,
        adopted,
        removed,
        problems,
    } = report;
    if *imported + *alone + *adopted + *removed > 0 || !problems.is_empty() {
        eprintln!("uploads: imported {imported}, {alone} alone, adopted {adopted}, removed {removed}");
    }
    for problem in problems {
        eprintln!("uploads: {problem}");
    }
}

/// Sweep the uploads every `every_ms` until the writer stops.
pub(crate) fn sweep_every(writer: fotela_core::Writer, every_ms: u64) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(every_ms.max(1)));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // The first tick is now, and the sweep at start has just run.
        tick.tick().await;
        loop {
            tick.tick().await;
            let w = writer.clone();
            let done = tokio::task::spawn_blocking(move || w.run(|inst| inst.sweep_uploads(now_ms(), false))).await;
            match done {
                Ok(Ok(report)) => say_sweep(&report),
                Ok(Err(e)) => {
                    eprintln!("error: sweeping uploads: {e}");
                    return;
                }
                Err(_) => return,
            }
        }
    });
}

/// `POST /api/v1/libraries/{slug}/has`
pub(crate) async fn has(State(app): State<Arc<App>>, Path(slug): Path<String>, body: Bytes) -> Response {
    let result = async {
        if !app.auth.libraries().iter().any(|l| l.slug.as_str() == slug) {
            return Err(Failure(StatusCode::NOT_FOUND, "not found".into()));
        }
        let hashes = parse_hashes(&body).map_err(bad)?;
        let viewer = app.clone();
        let report = tokio::task::spawn_blocking(move || viewer.viewer.hashes(&slug, &hashes))
            .await
            .map_err(|_| abandoned())??;
        Ok(([(header::CACHE_CONTROL, "no-store")], axum::Json(report)).into_response())
    };
    result.await.unwrap_or_else(respond)
}

/// Read `{"hashes": [...]}`: one to 1000 content hashes.
fn parse_hashes(body: &[u8]) -> Result<Vec<ContentHash>, String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    crate::serve::only_keys(object, &["hashes"])?;
    let list = match object.get("hashes") {
        Some(serde_json::Value::Array(list)) => list,
        Some(_) => return Err("\"hashes\" is not a list".into()),
        None => return Err("\"hashes\" is missing".into()),
    };
    if list.is_empty() || list.len() > 1000 {
        return Err("\"hashes\" has 1 to 1000 entries".into());
    }
    list.iter()
        .map(|h| {
            h.as_str()
                .and_then(|t| ContentHash::parse(t).ok())
                .ok_or_else(|| format!("{h} is not a content hash"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::tests::Library;
    use fotela_media::testkit::{JpegSpec, photo_jpeg};
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Duration;

    fn named(raw: &str) -> Result<String, Failure> {
        let mut headers = HeaderMap::new();
        headers.insert("fotela-name", HeaderValue::from_str(raw).unwrap());
        file_name(&headers)
    }

    #[test]
    fn a_guests_limits_count_an_ipv6_address_by_its_64_and_a_mapped_one_as_ipv4() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(guest_address(ip("2001:db8:1:2:aaaa::1")), ip("2001:db8:1:2::"));
        assert_eq!(
            guest_address(ip("2001:db8:1:2:bbbb::9")),
            guest_address(ip("2001:db8:1:2:aaaa::1"))
        );
        assert_ne!(guest_address(ip("2001:db8:1:3::1")), guest_address(ip("2001:db8:1:2::1")));
        assert_eq!(guest_address(ip("::ffff:192.0.2.7")), ip("192.0.2.7"));
        assert_eq!(guest_address(ip("192.0.2.7")), ip("192.0.2.7"));
    }

    #[test]
    fn a_guest_sends_only_the_types_the_importer_knows_and_names_themselves_by_the_journals_rule() {
        for name in ["IMG_0001.HEIC", "a.b.jpeg", "clip.MOV", "x.dng"] {
            assert!(guest_may_send(name), "{name}");
        }
        for name in ["notes.txt", "a.exe", "jpg", ".jpg", "photo.", "photo.jpg.html", ""] {
            assert!(!guest_may_send(name), "{name:?}");
        }
        let with = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(GUEST_NAME, HeaderValue::from_str(value).unwrap());
            guest_name(&headers).ok()
        };
        assert_eq!(with("Aunt%20May").as_deref(), Some("Aunt May"));
        assert_eq!(with("Zo%C3%AB").as_deref(), Some("Zo\u{eb}"));
        for refused in ["", "%20%20", "a%0Ab", "a%00b", "%FF", "x".repeat(65).as_str()] {
            assert_eq!(with(refused), None, "{refused:?}");
        }
        assert!(guest_name(&HeaderMap::new()).is_err());
    }

    #[test]
    fn a_file_name_is_plain_text_and_never_a_path() {
        assert_eq!(named("IMG_0001.HEIC").ok().as_deref(), Some("IMG_0001.HEIC"));
        assert_eq!(
            named("f%C3%A9te%20%E5%9B%BE.jpg").ok().as_deref(),
            Some("f\u{e9}te \u{56fe}.jpg")
        );
        for refused in [
            "",
            "a%2Fb.jpg",
            "..%2F..%2Fx",
            "a%5Cb.jpg",
            "a%00b.jpg",
            "a%0Ab.jpg",
            "a%0Db.jpg",
            "a%7Fb.jpg",
            "a%C2%85b.jpg",
            "a%C2%9Fb.jpg",
            "%FF.jpg",
            "%zz",
        ] {
            assert!(named(refused).is_err(), "{refused:?} was taken");
        }
        assert!(named(&"a".repeat(255)).is_ok());
        assert!(named(&"a".repeat(256)).is_err());
    }

    /// One connection, read a head at a time.
    struct Wire {
        stream: TcpStream,
    }

    impl Wire {
        fn open(lib: &Library) -> Wire {
            let stream = TcpStream::connect(&lib.addr).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            Wire { stream }
        }

        fn send(&mut self, bytes: &[u8]) {
            self.stream.write_all(bytes).unwrap();
        }

        /// The next head, up to its blank line.
        fn head(&mut self) -> String {
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                assert_eq!(self.stream.read(&mut byte).unwrap(), 1, "the connection ended inside a head");
                head.push(byte[0]);
            }
            String::from_utf8(head).unwrap()
        }

        /// The answer after any interim ones: its head and its body.
        fn answer(&mut self) -> Reply {
            let mut head = self.head();
            let mut interim = Vec::new();
            while status_of(&head) == 104 {
                interim.push(head);
                head = self.head();
            }
            let length: usize = header_of(&head, "content-length").map_or(0, |v| v.parse().unwrap());
            let mut body = vec![0u8; length];
            self.stream.read_exact(&mut body).unwrap();
            Reply { interim, head, body }
        }
    }

    struct Reply {
        interim: Vec<String>,
        head: String,
        body: Vec<u8>,
    }

    impl Reply {
        fn status(&self) -> u16 {
            status_of(&self.head)
        }

        fn header(&self, name: &str) -> Option<String> {
            header_of(&self.head, name)
        }

        fn json(&self) -> serde_json::Value {
            serde_json::from_slice(&self.body).unwrap()
        }
    }

    fn status_of(head: &str) -> u16 {
        head.split(' ').nth(1).unwrap().parse().unwrap()
    }

    fn header_of(head: &str, name: &str) -> Option<String> {
        head.lines().skip(1).find_map(|line| {
            let (n, v) = line.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
        })
    }

    fn picture(label: &str) -> Vec<u8> {
        let spec = JpegSpec {
            date_time_original: Some("2022:05:06 07:08:09"),
            payload: label.as_bytes(),
            ..Default::default()
        };
        photo_jpeg(&spec, 64, 32)
    }

    fn hash_of(bytes: &[u8]) -> String {
        blake3::hash(bytes).to_hex().to_string()
    }

    /// A request head: the page's own checks, `extra` lines, a `Content-Length`.
    fn head(lib: &Library, line: &str, extra: &[&str], length: usize) -> Vec<u8> {
        let mut text = format!(
            "{line} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nX-Fotela-Request: 1\r\n",
            lib.addr
        );
        for l in extra {
            text.push_str(l);
            text.push_str("\r\n");
        }
        text.push_str(&format!("Content-Length: {length}\r\n\r\n"));
        text.into_bytes()
    }

    const NEW: &str = "POST /api/v1/libraries/family/uploads";

    fn post(lib: &Library, extra: &[&str], body: &[u8]) -> Reply {
        let mut wire = Wire::open(lib);
        wire.send(&head(lib, NEW, extra, body.len()));
        wire.send(body);
        wire.answer()
    }

    fn path_of(location: &str) -> String {
        location.split_once("/api/").map(|(_, rest)| format!("/api/{rest}")).unwrap()
    }

    fn simple(lib: &Library, line: &str, extra: &[&str]) -> Reply {
        let mut wire = Wire::open(lib);
        wire.send(&head(lib, line, extra, 0));
        wire.answer()
    }

    #[test]
    fn an_upload_is_imported_and_answered_in_headers() {
        let lib = Library::new(vec![]);
        let bytes = picture("one");
        let reply = post(&lib, &["Fotela-Name: one%20photo.jpg", "Upload-Complete: ?1"], &bytes);
        assert_eq!(reply.status(), 201, "{}", String::from_utf8_lossy(&reply.body));
        assert_eq!(reply.interim.len(), 1);
        assert!(reply.interim[0].contains("Location: http://"), "{:?}", reply.interim);
        assert_eq!(reply.header("fotela-outcome").as_deref(), Some("imported"));
        let asset = reply.header("fotela-asset").unwrap();
        assert_eq!(reply.header("upload-offset").unwrap(), bytes.len().to_string());
        assert_eq!(reply.header("cache-control").as_deref(), Some("no-store"));
        assert!(reply.header("location").unwrap().contains("/api/v1/uploads/"));
        let json = reply.json();
        assert_eq!(json["outcome"], "imported");
        assert_eq!(json["asset_id"], asset.as_str());
        assert_eq!(json["offset"], bytes.len());
        let hash = ContentHash::parse(&hash_of(&bytes)).unwrap();
        assert_eq!(
            lib.app.viewer.asset_with("family", &hash).unwrap().as_deref(),
            Some(asset.as_str())
        );
    }

    #[test]
    fn a_cut_upload_continues_from_the_recorded_offset() {
        let lib = Library::new(vec![]);
        let bytes = picture(&"cut".repeat(2000));
        let half = bytes.len() / 2;
        let mut wire = Wire::open(&lib);
        wire.send(&head(
            &lib,
            NEW,
            &["Fotela-Name: cut.jpg", "Upload-Complete: ?1"],
            bytes.len(),
        ));
        let interim = wire.head();
        assert_eq!(status_of(&interim), 104);
        let location = header_of(&interim, "location").unwrap();
        wire.send(&bytes[..half]);
        std::thread::sleep(Duration::from_millis(300));
        drop(wire);
        let path = path_of(&location);
        let mut recorded = None;
        for _ in 0..50 {
            let reply = simple(&lib, &format!("GET {path}"), &[]);
            assert_eq!(reply.status(), 204);
            assert_eq!(reply.header("upload-complete").as_deref(), Some("?0"));
            let offset: usize = reply.header("upload-offset").unwrap().parse().unwrap();
            if offset == half {
                recorded = Some(offset);
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let offset = recorded.expect("the bytes that arrived are recorded");
        let mut wire = Wire::open(&lib);
        wire.send(&head(
            &lib,
            &format!("PATCH {path}"),
            &[
                &format!("Upload-Offset: {offset}"),
                "Content-Type: application/partial-upload",
            ],
            bytes.len() - offset,
        ));
        wire.send(&bytes[offset..]);
        let reply = wire.answer();
        assert_eq!(reply.status(), 200, "{}", String::from_utf8_lossy(&reply.body));
        assert!(reply.interim.is_empty());
        assert_eq!(reply.header("fotela-outcome").as_deref(), Some("imported"));
        let hash = ContentHash::parse(&hash_of(&bytes)).unwrap();
        assert!(lib.app.viewer.asset_with("family", &hash).unwrap().is_some());
    }

    #[test]
    fn a_patch_at_the_wrong_offset_is_refused_with_the_right_one() {
        let lib = Library::new(vec![]);
        let reply = post(&lib, &["Fotela-Name: part.jpg", "Upload-Complete: ?0"], b"hello");
        assert_eq!(reply.status(), 201, "{}", String::from_utf8_lossy(&reply.body));
        assert_eq!(reply.header("upload-offset").as_deref(), Some("5"));
        let path = path_of(&reply.header("location").unwrap());
        let mut wire = Wire::open(&lib);
        wire.send(&head(&lib, &format!("PATCH {path}"), &["Upload-Offset: 3"], 2));
        wire.send(b"lo");
        let reply = wire.answer();
        assert_eq!(reply.status(), 409);
        assert_eq!(reply.header("upload-offset").as_deref(), Some("5"));
        let reply = simple(&lib, &format!("GET {path}"), &[]);
        assert_eq!(reply.header("upload-offset").as_deref(), Some("5"));
        let reply = simple(&lib, &format!("DELETE {path}"), &[]);
        assert_eq!(reply.status(), 204);
        assert_eq!(simple(&lib, &format!("GET {path}"), &[]).status(), 404);
    }

    #[test]
    fn a_new_request_stops_the_one_still_receiving() {
        let lib = Library::new(vec![]);
        let mut first = Wire::open(&lib);
        first.send(&head(&lib, NEW, &["Fotela-Name: slow.jpg", "Upload-Complete: ?1"], 100));
        let location = header_of(&first.head(), "location").unwrap();
        first.send(b"0123456789");
        std::thread::sleep(Duration::from_millis(500));
        let path = path_of(&location);
        let reply = simple(&lib, &format!("GET {path}"), &[]);
        assert_eq!(reply.status(), 204);
        assert_eq!(reply.header("upload-offset").as_deref(), Some("10"));
        // The first request is told it was taken over.
        let told = first.answer();
        assert_eq!(told.status(), 409);
        assert_eq!(told.header("upload-offset").as_deref(), Some("10"));
        // And the place is free again.
        let mut wire = Wire::open(&lib);
        wire.send(&head(
            &lib,
            &format!("PATCH {path}"),
            &["Upload-Offset: 10", "Upload-Complete: ?0"],
            2,
        ));
        wire.send(b"ab");
        let reply = wire.answer();
        assert_eq!(reply.status(), 204);
        assert_eq!(reply.header("upload-offset").as_deref(), Some("12"));
    }

    #[test]
    fn a_known_hash_is_answered_as_a_duplicate_after_the_body() {
        let lib = Library::new(vec![]);
        let bytes = picture("twice");
        let first = post(&lib, &["Fotela-Name: a.jpg"], &bytes);
        assert_eq!(first.header("fotela-outcome").as_deref(), Some("imported"));
        let asset = first.header("fotela-asset").unwrap();
        let hash = format!("Fotela-Content-Hash: {}", hash_of(&bytes));
        let again = post(&lib, &["Fotela-Name: b.jpg", &hash], &bytes);
        assert_eq!(again.status(), 200);
        assert!(again.interim.is_empty());
        assert_eq!(again.header("fotela-outcome").as_deref(), Some("duplicate"));
        assert_eq!(again.header("fotela-asset").as_deref(), Some(asset.as_str()));
    }

    #[test]
    fn the_preflight_names_the_limit() {
        let lib = Library::new(vec![]);
        let mut wire = Wire::open(&lib);
        wire.send(
            format!(
                "OPTIONS /api/v1/libraries/family/uploads HTTP/1.1\r\nHost: {}\r\n\r\n",
                lib.addr
            )
            .as_bytes(),
        );
        let reply = wire.answer();
        assert_eq!(reply.status(), 200);
        assert_eq!(reply.header("upload-limit").as_deref(), Some("107374182400"));
        assert_eq!(reply.header("cache-control").as_deref(), Some("no-store"));
    }

    /// Look only can begin while an upload's bytes come in, and the desk's own answer refuses it then.
    #[test]
    fn an_upload_refused_as_look_only_begins_is_told_the_same_time_as_any_other_change() {
        let refused = respond(Error::LookOnly.into());
        let again = Failure::from(Error::LookOnly).into_response();
        assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(refused.headers()[header::RETRY_AFTER], again.headers()[header::RETRY_AFTER]);
    }

    #[test]
    fn a_ninth_upload_at_once_is_told_to_retry() {
        let lib = Library::new(vec![]);
        let mut open = Vec::new();
        for n in 0..AT_ONCE {
            let mut wire = Wire::open(&lib);
            wire.send(&head(
                &lib,
                NEW,
                &[&format!("Fotela-Name: slow{n}.jpg"), "Upload-Complete: ?1"],
                100,
            ));
            assert_eq!(status_of(&wire.head()), 104);
            open.push(wire);
        }
        let reply = post(&lib, &["Fotela-Name: ninth.jpg", "Upload-Complete: ?1"], b"abc");
        assert_eq!(reply.status(), 503);
        assert_eq!(reply.header("retry-after").as_deref(), Some("30"));
        drop(open);
    }

    fn has(lib: &Library, body: &str) -> Reply {
        let mut wire = Wire::open(lib);
        wire.send(&head(
            lib,
            "POST /api/v1/libraries/family/has",
            &["Content-Type: application/json"],
            body.len(),
        ));
        wire.send(body.as_bytes());
        wire.answer()
    }

    #[test]
    fn the_hash_query_lists_what_is_missing_and_what_was_purged() {
        let lib = Library::new(vec![]);
        let bytes = picture("known");
        let imported = post(&lib, &["Fotela-Name: k.jpg"], &bytes);
        assert_eq!(imported.header("fotela-outcome").as_deref(), Some("imported"));
        let known = hash_of(&bytes);
        let unknown = hash_of(b"nobody has this");
        let reply = has(&lib, &format!(r#"{{"hashes":["{known}","{unknown}"]}}"#));
        assert_eq!(reply.status(), 200, "{}", String::from_utf8_lossy(&reply.body));
        assert_eq!(reply.header("cache-control").as_deref(), Some("no-store"));
        let asset = imported.header("fotela-asset").expect("an import names its asset");
        assert_eq!(
            reply.json(),
            serde_json::json!({"found": {known: asset}, "missing": [unknown], "purged": [], "trashed": []})
        );
    }

    #[test]
    fn a_hash_query_with_a_bad_hash_or_too_many_is_refused() {
        let lib = Library::new(vec![]);
        let good = hash_of(b"x");
        let many = vec![format!("\"{good}\""); 1001].join(",");
        for body in [
            "not json".to_owned(),
            "[]".to_owned(),
            "{}".to_owned(),
            r#"{"hashes":[]}"#.to_owned(),
            r#"{"hashes":"abc"}"#.to_owned(),
            r#"{"hashes":["abc"]}"#.to_owned(),
            r#"{"hashes":[5]}"#.to_owned(),
            format!(r#"{{"hashes":["{good}"],"extra":1}}"#),
            format!(r#"{{"hashes":[{many}]}}"#),
        ] {
            let reply = has(&lib, &body);
            assert_eq!(reply.status(), 400, "{body:.80}");
        }
        let nowhere = {
            let mut wire = Wire::open(&lib);
            let body = format!(r#"{{"hashes":["{good}"]}}"#);
            wire.send(&head(
                &lib,
                "POST /api/v1/libraries/nowhere/has",
                &["Content-Type: application/json"],
                body.len(),
            ));
            wire.send(body.as_bytes());
            wire.answer()
        };
        assert_eq!(nowhere.status(), 404);
    }
}

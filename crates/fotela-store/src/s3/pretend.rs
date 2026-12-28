//! A storage for tests, on this computer: it speaks enough of S3 for [`super::Client`], checks every
//! signature and digest, and fails in the ways real ones do when it is told to.

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use zeroize::Zeroizing;

use super::{Access, hex, sign, xml};

const KEY_ID: &str = "PRETENDKEY";
const SECRET: &str = "a secret/of+the pretend storage";
const BUCKET: &str = "bucket";

/// What goes wrong. Nothing, unless a test says so.
#[derive(Debug, Clone, Default)]
pub struct Trouble {
    /// So many writes are done, and the connection is closed instead of an answer.
    pub lost_answers: u32,
    /// The same, for parts of a file only.
    pub lost_parts: u32,
    /// So many requests are answered with this status, and nothing is done.
    pub refuse: Option<(u32, u16)>,
    /// Requests with this method, or all with "", are answered with this status and code.
    pub deny: Option<(&'static str, u16, &'static str)>,
    /// Whose a folder is may not be asked, and everything else goes on.
    pub hides_the_owner: bool,
    /// Every connection is closed at once.
    pub away: bool,
    /// It answers so many more requests and is away then.
    pub leaves_after: Option<u32>,
    /// Requests are read and never answered.
    pub silent: bool,
    /// A write is done, and answered only after this long.
    pub slow_answers: Option<Duration>,
    /// It has room for so many bytes. A body that does not fit breaks the connection part way.
    pub room: Option<u64>,
    /// A file is sent only up to this many bytes, and then the connection is closed.
    pub cut_reads: Option<u64>,
    /// A file is sent only up to this many bytes, and then nothing more comes.
    pub stalled_reads: Option<u64>,
    /// Of a body only the first bytes are taken, and then no more.
    pub stalled_writes: bool,
    /// One byte of every file that is read is wrong.
    pub damaged_reads: bool,
    /// Listings show what was there when this was set.
    pub old_listing: bool,
    /// `If-None-Match` is not known: on files sent whole, and on the last step of those in parts.
    pub replaces: bool,
    pub replaces_parts: bool,
    /// A digest that does not fit is not noticed.
    pub takes_damage: bool,
    /// A listing names every file, also where only the folders are asked for.
    pub lists_no_folders: bool,
    /// So many names to a page of a listing, in place of 1,000.
    pub page: Option<usize>,
}

#[derive(Default)]
struct State {
    files: BTreeMap<String, Vec<u8>>,
    /// By id: the file's name and its parts.
    uploads: BTreeMap<String, (String, BTreeMap<u32, Vec<u8>>)>,
    made: u32,
    listing: Option<BTreeMap<String, u64>>,
    trouble: Trouble,
    /// `PUT name`, one for each request that was understood.
    asked: Vec<String>,
    connections: usize,
}

pub struct Pretend {
    at: SocketAddr,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
}

impl Pretend {
    pub fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a port of this computer");
        let at = listener.local_addr().unwrap();
        let state = Arc::<Mutex<State>>::default();
        let stop = Arc::<AtomicBool>::default();
        let (shared, stopped) = (state.clone(), stop.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    return;
                }
                let (Ok(stream), state, stopped) = (stream, shared.clone(), stopped.clone()) else {
                    continue;
                };
                std::thread::spawn(move || {
                    let _ = serve(stream, &state, &stopped);
                });
            }
        });
        Self { at, state, stop }
    }

    /// Where it is, with the key that opens it.
    pub fn access(&self, folder: &str) -> Access {
        Access {
            endpoint: format!("http://{}", self.at),
            region: "auto".into(),
            bucket: BUCKET.into(),
            folder: folder.into(),
            key_id: KEY_ID.into(),
            secret: Zeroizing::new(SECRET.into()),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn trouble(&self, trouble: Trouble) {
        let mut state = self.state();
        let sizes = || state.files.iter().map(|(n, b)| (n.clone(), b.len() as u64)).collect();
        state.listing = trouble.old_listing.then(sizes);
        state.trouble = trouble;
    }

    /// The names of every file, with their folders.
    pub fn names(&self) -> Vec<String> {
        self.state().files.keys().cloned().collect()
    }

    /// The same without the records of whose the folder is.
    pub fn originals(&self) -> Vec<String> {
        let mut names = self.names();
        names.retain(|name| !name.contains("/owner/"));
        names
    }

    pub fn file(&self, name: &str) -> Option<Vec<u8>> {
        self.state().files.get(name).cloned()
    }

    /// Puts a file there behind the client's back, or takes it away.
    pub fn set_file(&self, name: &str, bytes: Option<&[u8]>) {
        let mut state = self.state();
        match bytes {
            Some(bytes) => state.files.insert(name.to_owned(), bytes.to_vec()),
            None => state.files.remove(name),
        };
    }

    /// How many files were begun in parts and neither finished nor given up.
    pub fn unfinished(&self) -> usize {
        self.state().uploads.len()
    }

    /// How many connections were made to it.
    pub fn connections(&self) -> usize {
        self.state().connections
    }

    /// What was asked since the last call: the method, the name and the query.
    pub fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.state().asked)
    }
}

impl Drop for Pretend {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.at);
    }
}

struct Asked {
    method: String,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
}

impl Asked {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    fn parameter(&self, name: &str) -> Option<String> {
        let pairs = self.query.split('&').filter_map(|p| p.split_once('='));
        pairs.into_iter().find(|(n, _)| *n == name).map(|(_, v)| decode(v))
    }

    /// Whether the signature is the one the key gives for what arrived.
    fn is_signed(&self) -> bool {
        let part = |name: &str| {
            let line = self.header("authorization")?;
            let after = line.split_once(&format!("{name}="))?.1;
            Some(after.split(',').next().unwrap_or(after).to_owned())
        };
        let (Some(names), Some(stamp), Some(body)) = (
            part("SignedHeaders"),
            self.header("x-amz-date"),
            self.header("x-amz-content-sha256"),
        ) else {
            return false;
        };
        let Some(headers) = names
            .split(';')
            .map(|n| Some((n, self.header(n)?.to_owned())))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        // What asks for a thing not to be done has to be signed, or somebody on the way could drop it.
        let guarded = self.headers.iter().all(|(n, _)| {
            !(n == "host" || n == "if-none-match" || n == "range" || n.starts_with("x-amz-")) || names.split(';').any(|s| s == n)
        });
        let request = sign::Request {
            method: &self.method,
            path: &self.path,
            query: &self.query,
            headers: &headers,
            body,
        };
        guarded && self.header("authorization") == Some(&sign::authorization(&request, "auto", KEY_ID, SECRET, stamp))
    }
}

fn decode(text: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        match b {
            b'%' => {
                let digits = [bytes.next().unwrap_or(b'0'), bytes.next().unwrap_or(b'0')];
                let digits = std::str::from_utf8(&digits).unwrap_or("00");
                out.push(u8::from_str_radix(digits, 16).unwrap_or(b'?'));
            }
            b => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn read_head(from: &mut impl BufRead) -> io::Result<Option<Asked>> {
    let mut line = String::new();
    if from.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let mut words = line.split_whitespace();
    let (Some(method), Some(target)) = (words.next(), words.next()) else {
        return Ok(None);
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut asked = Asked {
        method: method.into(),
        path: path.into(),
        query: query.into(),
        headers: Vec::new(),
    };
    loop {
        let mut line = String::new();
        from.read_line(&mut line)?;
        let Some((name, value)) = line.trim_end().split_once(':') else {
            return Ok(Some(asked));
        };
        asked.headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
    }
}

struct Answer {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

fn answer(status: u16, body: impl Into<Vec<u8>>) -> Answer {
    Answer {
        status,
        headers: Vec::new(),
        body: body.into(),
    }
}

fn refusal(status: u16, code: &str) -> Answer {
    answer(
        status,
        format!("<?xml version=\"1.0\"?><Error><Code>{code}</Code><Message>as the test wants it</Message></Error>"),
    )
}

/// Holds a connection open without a word, until the storage is dropped.
fn wait(stop: &AtomicBool) {
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn serve(stream: TcpStream, state: &Mutex<State>, stop: &AtomicBool) -> io::Result<()> {
    let mut from = BufReader::new(stream.try_clone()?);
    let mut to = stream;
    {
        let mut state = state.lock().unwrap();
        state.connections += 1;
        if state.trouble.away {
            return Ok(());
        }
    }
    while let Some(asked) = read_head(&mut from)? {
        let trouble = state.lock().unwrap().trouble.clone();
        if trouble.away {
            return Ok(());
        }
        if let Some(left) = &mut state.lock().unwrap().trouble.leaves_after {
            if *left == 0 {
                return Ok(());
            }
            *left -= 1;
        }
        if trouble.silent {
            wait(stop);
            return Ok(());
        }
        let length = asked.header("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
        // Before the body, as a storage does that was asked first.
        let early = before(&asked, &mut state.lock().unwrap());
        let asks_first = asked.header("expect").is_some();
        let mut close = asked.header("connection") == Some("close");
        let answer = match early {
            Some(answer) if asks_first => {
                close = true;
                answer
            }
            early => {
                if asks_first {
                    to.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
                }
                let used: usize = {
                    let state = state.lock().unwrap();
                    let parts = state.uploads.values().flat_map(|(_, parts)| parts.values());
                    state.files.values().chain(parts).map(Vec::len).sum()
                };
                if trouble.room.is_some_and(|room| used as u64 + length > room) && length > 0 {
                    io::copy(&mut from.by_ref().take(length / 2), &mut io::sink())?;
                    return Ok(());
                }
                if trouble.stalled_writes && length > 0 {
                    wait(stop);
                    return Ok(());
                }
                let mut body = vec![0; length as usize];
                from.read_exact(&mut body)?;
                match early {
                    Some(answer) => answer,
                    None => act(&asked, body, &mut state.lock().unwrap()),
                }
            }
        };
        {
            let mut state = state.lock().unwrap();
            let writes = asked.method != "GET" && asked.method != "HEAD";
            let is_part = asked.parameter("partNumber").is_some();
            let Trouble {
                lost_answers,
                lost_parts,
                ..
            } = &mut state.trouble;
            let lost = if is_part && *lost_parts > 0 {
                lost_parts
            } else {
                lost_answers
            };
            if writes && *lost > 0 {
                *lost -= 1;
                return Ok(());
            }
        }
        if let Some(slow) = trouble
            .slow_answers
            .filter(|_| asked.method != "GET" && asked.method != "HEAD")
        {
            std::thread::sleep(slow);
        }
        let bodyless = asked.method == "HEAD" || answer.status == 204;
        let mut head = format!("HTTP/1.1 {} As told\r\n", answer.status);
        for (name, value) in &answer.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        if !answer.headers.iter().any(|(n, _)| *n == "content-length") && answer.status != 204 {
            head.push_str(&format!("content-length: {}\r\n", answer.body.len()));
        }
        if close {
            head.push_str("connection: close\r\n");
        }
        to.write_all(format!("{head}\r\n").as_bytes())?;
        let is_file = asked.method == "GET" && asked.query.is_empty() && answer.status < 300;
        match trouble.cut_reads.or(trouble.stalled_reads).filter(|_| is_file) {
            Some(cut) if cut < answer.body.len() as u64 => {
                to.write_all(&answer.body[..cut as usize])?;
                if trouble.stalled_reads.is_some() {
                    wait(stop);
                }
                return Ok(());
            }
            _ if !bodyless => to.write_all(&answer.body)?,
            _ => {}
        }
        if close {
            return Ok(());
        }
    }
    Ok(())
}

/// The file's name in the bucket. Empty for the bucket itself.
fn key(asked: &Asked) -> Option<String> {
    let rest = asked.path.strip_prefix(&format!("/{BUCKET}"))?;
    Some(decode(rest.trim_start_matches('/')))
}

/// What is refused without reading the body.
fn before(asked: &Asked, state: &mut State) -> Option<Answer> {
    let Some(key) = key(asked) else {
        return Some(refusal(404, "NoSuchBucket"));
    };
    let mark = if asked.query.is_empty() { "" } else { "?" };
    state.asked.push(format!("{} {key}{mark}{}", asked.method, asked.query));
    // A body in chunks is not read here, and what is left of one would be taken for the next request.
    if asked.header("transfer-encoding").is_some() {
        return Some(refusal(411, "MissingContentLength"));
    }
    if !asked.is_signed() {
        return Some(refusal(403, "SignatureDoesNotMatch"));
    }
    if let Some((times, status)) = &mut state.trouble.refuse
        && *times > 0
    {
        *times -= 1;
        return Some(refusal(*status, "AsTold"));
    }
    if let Some((method, status, code)) = state.trouble.deny
        && asked.method.starts_with(method)
    {
        return Some(refusal(status, code));
    }
    if state.trouble.hides_the_owner && key.contains("/owner/") {
        return Some(refusal(403, "AccessDenied"));
    }
    is_taken(asked, &key, state).then(|| refusal(412, "PreconditionFailed"))
}

/// Whether it may only be made where nothing is, and something is.
fn is_taken(asked: &Asked, key: &str, state: &State) -> bool {
    let last_step = asked.method == "POST" && asked.parameter("uploadId").is_some();
    let replaces = match last_step {
        true => state.trouble.replaces_parts,
        false => state.trouble.replaces,
    };
    asked.header("if-none-match") == Some("*") && state.files.contains_key(key) && !replaces
}

fn act(asked: &Asked, body: Vec<u8>, state: &mut State) -> Answer {
    let key = key(asked).expect("it was looked at");
    let digest = hex(ring::digest::digest(&ring::digest::SHA256, &body).as_ref());
    if asked.header("x-amz-content-sha256") != Some(&digest) && !state.trouble.takes_damage {
        return refusal(400, "XAmzContentSHA256Mismatch");
    }
    // Again, in one step with the writing: another may have made it while the body came.
    if is_taken(asked, &key, state) {
        return refusal(412, "PreconditionFailed");
    }
    let upload = asked.parameter("uploadId");
    match (asked.method.as_str(), upload) {
        ("GET", _) if key.is_empty() && asked.parameter("uploads").is_some() => list_uploads(asked, state),
        ("GET", _) if key.is_empty() => list(asked, state),
        ("GET" | "HEAD", _) => {
            let Some(file) = state.files.get(&key) else {
                return refusal(404, "NoSuchKey");
            };
            let mut file = file.clone();
            if state.trouble.damaged_reads
                && let Some(byte) = file.last_mut()
            {
                *byte ^= 1;
            }
            let range = asked.header("range").and_then(|r| r.strip_prefix("bytes=")?.split_once('-'));
            let range = range.and_then(|(from, to)| Some((from.parse::<usize>().ok()?, to.parse::<usize>().ok())));
            match range {
                Some((from, _)) if from >= file.len() => refusal(416, "InvalidRange"),
                Some((from, to)) => {
                    let to = to.map_or(file.len(), |to| file.len().min(to + 1));
                    Answer {
                        status: 206,
                        headers: vec![("content-range", format!("bytes {from}-{}/{}", to - 1, file.len()))],
                        body: file[from..to].to_vec(),
                    }
                }
                None => Answer {
                    status: 200,
                    headers: vec![("content-length", file.len().to_string())],
                    body: file,
                },
            }
        }
        ("PUT", None) => {
            state.files.insert(key, body);
            answer(200, "")
        }
        ("PUT", Some(id)) => {
            let number = asked.parameter("partNumber").and_then(|n| n.parse().ok()).unwrap_or(0);
            let Some((_, parts)) = state.uploads.get_mut(&id) else {
                return refusal(404, "NoSuchUpload");
            };
            parts.insert(number, body);
            let mut done = answer(200, "");
            done.headers.push(("etag", format!("\"{digest}\"")));
            done
        }
        ("POST", None) => {
            state.made += 1;
            let id = format!("up/load+{}", state.made);
            state.uploads.insert(id.clone(), (key, BTreeMap::new()));
            answer(200, format!("<R><UploadId>{id}</UploadId></R>"))
        }
        ("POST", Some(id)) => {
            let Some((_, parts)) = state.uploads.get(&id) else {
                return refusal(404, "NoSuchUpload");
            };
            let text = String::from_utf8_lossy(&body);
            let mut file = Vec::new();
            for part in xml::all(&text, "Part") {
                let number = xml::text(part, "PartNumber").and_then(|n| n.parse().ok()).unwrap_or(0);
                let Some(bytes) = parts.get(&number) else {
                    return refusal(400, "InvalidPart");
                };
                let tag = hex(ring::digest::digest(&ring::digest::SHA256, bytes).as_ref());
                if xml::text(part, "ETag") != Some(format!("\"{tag}\"")) {
                    return refusal(400, "InvalidPart");
                }
                file.extend_from_slice(bytes);
            }
            state.uploads.remove(&id);
            state.files.insert(key, file);
            answer(200, "\n<?xml version=\"1.0\"?><CompleteMultipartUploadResult/>")
        }
        ("DELETE", None) => {
            state.files.remove(&key);
            answer(204, "")
        }
        ("DELETE", Some(id)) => match state.uploads.remove(&id) {
            Some(_) => answer(204, ""),
            None => refusal(404, "NoSuchUpload"),
        },
        _ => refusal(405, "MethodNotAllowed"),
    }
}

fn list(asked: &Asked, state: &State) -> Answer {
    let prefix = asked.parameter("prefix").unwrap_or_default();
    let after = asked.parameter("continuation-token").unwrap_or_default();
    let now = || state.files.iter().map(|(n, b)| (n.clone(), b.len() as u64)).collect();
    let files = state.listing.clone().unwrap_or_else(now);
    let page = state.trouble.page.unwrap_or(1000);
    let delimiter = asked.parameter("delimiter").filter(|_| !state.trouble.lists_no_folders);
    let mut found: BTreeMap<String, Option<u64>> = BTreeMap::new();
    for (name, len) in files.iter().filter(|(n, _)| n.starts_with(&prefix)) {
        let folder = (delimiter.as_deref()).and_then(|d| {
            name[prefix.len()..]
                .find(d)
                .map(|at| name[..prefix.len() + at + d.len()].to_owned())
        });
        match folder {
            Some(folder) => found.insert(folder, None),
            None => found.insert(name.clone(), Some(*len)),
        };
    }
    let mut found: Vec<_> = found.into_iter().filter(|(n, _)| *n > after).collect();
    let more = found.len() > page;
    found.truncate(page);
    let entries: String = (found.iter())
        .map(|(n, len)| match len {
            Some(len) => format!("<Contents><Key>{}</Key><Size>{len}</Size></Contents>", xml::escape(n)),
            None => format!("<CommonPrefixes><Prefix>{}</Prefix></CommonPrefixes>", xml::escape(n)),
        })
        .collect();
    let next = match found.last() {
        Some((last, _)) if more => format!("<NextContinuationToken>{}</NextContinuationToken>", xml::escape(last)),
        _ => String::new(),
    };
    answer(
        200,
        format!("<ListBucketResult xmlns=\"x\"><IsTruncated>{more}</IsTruncated>{entries}{next}</ListBucketResult>"),
    )
}

fn list_uploads(asked: &Asked, state: &State) -> Answer {
    let prefix = asked.parameter("prefix").unwrap_or_default();
    let after = asked.parameter("upload-id-marker").unwrap_or_default();
    let page = state.trouble.page.unwrap_or(1000);
    let mut found: Vec<_> = state
        .uploads
        .iter()
        .filter(|(id, (name, _))| name.starts_with(&prefix) && **id > after)
        .collect();
    let more = found.len() > page;
    found.truncate(page);
    let entries: String = found
        .iter()
        .map(|(id, (name, _))| format!("<Upload><Key>{name}</Key><UploadId>{id}</UploadId></Upload>"))
        .collect();
    let next = match found.last() {
        Some((id, (name, _))) if more => {
            format!("<NextKeyMarker>{name}</NextKeyMarker><NextUploadIdMarker>{id}</NextUploadIdMarker>")
        }
        _ => String::new(),
    };
    answer(
        200,
        format!("<ListMultipartUploadsResult><IsTruncated>{more}</IsTruncated>{next}{entries}</ListMultipartUploadsResult>"),
    )
}

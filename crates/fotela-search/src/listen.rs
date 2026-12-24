//! `fotela-search serve --listen <address>`: the helper for fotela on
//! another computer (OpenSpec `semantic-search`, decision 10).
//!
//! A front that takes TLS 1.3 connections, at most [`MAX_CONNECTIONS`] at a
//! time. On each, the first line must hold this helper's token (compared in
//! constant time, read within [`DEADLINE`] of the connection, with nothing
//! read before it); then the front runs the ordinary `fotela-search serve`
//! as a child process for that connection and passes requests and answers
//! both ways, one answer for each request. A closed connection ends its
//! process, which gives its memory back; a request the child cannot read
//! ends that connection, never the front.
//!
//! The key, the self-signed certificate and the token are made at the first
//! start, in `<models>/remote/`. The pairing code (the token and the
//! certificate's SHA-256) is printed when the front starts and by
//! `fotela-search pair`; fotela checks the certificate by it.

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;

/// Connections served at once; one more is closed at once.
pub const MAX_CONNECTIONS: usize = 4;
/// How long the handshake and the token may take.
pub const DEADLINE: Duration = Duration::from_secs(10);
/// A connection with no request for this long is closed (fotela closes its own after 10 minutes).
const IDLE: Duration = Duration::from_secs(3600);
/// The longest first line.
const MAX_FIRST: u64 = 1024;
/// The longest answer of the child: a vector.
pub(crate) const MAX_ANSWER: u64 = 1 << 20;
/// How often a connection waiting for the helper's answer is looked at, to end the helper when it
/// was closed.
pub(crate) const WATCH: Duration = Duration::from_millis(200);
const CODE_PREFIX: &str = "fs1";

/// A key and its certificate.
type Pair = (Vec<u8>, Vec<u8>);

/// The helper's own key, certificate and token.
pub struct Identity {
    key: Vec<u8>,
    certificate: Vec<u8>,
    token: String,
}

impl Identity {
    pub(crate) fn folder(models: &Path) -> PathBuf {
        models.join("remote")
    }

    /// The key and certificate kept in `models`; `None` only when there is no certificate. The
    /// certificate is written after the key: with it, the key is there and whole.
    fn kept(models: &Path) -> Result<Option<Pair>, String> {
        let read = |name: &str| std::fs::read(Identity::folder(models).join(name));
        match read("certificate.der") {
            Ok(certificate) => match read("key.der") {
                Ok(key) => Ok(Some((key, certificate))),
                Err(e) => Err(unreadable(models, "key.der", &e)),
            },
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(unreadable(models, "certificate.der", &e)),
        }
    }

    /// The identity kept in `models`, made the first time. It is never made again in the place of
    /// one that cannot be read: every fotela paired with this helper knows its certificate.
    pub fn load_or_make(models: &Path) -> Result<Identity, String> {
        let dir = Identity::folder(models);
        let whole = || {
            Ok::<_, String>(match (Identity::kept(models)?, Identity::token(models)) {
                (Some((key, certificate)), Some(token)) => Some(Identity { key, certificate, token }),
                _ => None,
            })
        };
        if let Some(identity) = whole()? {
            return Ok(identity);
        }
        // One program at a time makes it (a helper that starts, a household added): a code with the
        // fingerprint of a certificate written over would never pair.
        let failed = |e: std::io::Error| format!("{}: {e}", dir.display());
        std::fs::create_dir_all(&dir).map_err(failed)?;
        let lock = open_private(&dir.join("identity.lock")).map_err(failed)?;
        lock.lock().map_err(failed)?;
        if let Some(identity) = whole()? {
            return Ok(identity);
        }
        if Identity::kept(models)?.is_some() {
            return Err(format!(
                "{} cannot be read: make another with pair --reset",
                dir.join("token").display()
            ));
        }
        // The token is written last, and a household is added after it: with either, there was a
        // certificate.
        let no_token = std::fs::read(dir.join("token")).is_err_and(|e| e.kind() == ErrorKind::NotFound);
        if !no_token || !crate::households::labels(models)?.is_empty() {
            return Err(unreadable(models, "certificate.der", &ErrorKind::NotFound.into()));
        }
        let key = rcgen::KeyPair::generate().map_err(|e| format!("no key could be made: {e}"))?;
        let params = rcgen::CertificateParams::new(vec!["fotela-search".to_owned()])
            .map_err(|e| format!("no certificate could be made: {e}"))?;
        let certificate = params
            .self_signed(&key)
            .map_err(|e| format!("no certificate could be made: {e}"))?;
        let identity = Identity {
            key: key.serialize_der(),
            certificate: certificate.der().to_vec(),
            token: new_token()?,
        };
        write_private(&dir.join("key.der"), &identity.key)?;
        write_private(&dir.join("certificate.der"), &identity.certificate)?;
        write_private(&dir.join("token"), identity.token.as_bytes())?;
        Ok(identity)
    }

    /// The token as kept now, read again for each connection so that `pair --reset` unpairs at
    /// once, without starting the helper again.
    fn token(models: &Path) -> Option<String> {
        let token = std::fs::read(Identity::folder(models).join("token")).ok()?;
        String::from_utf8(token)
            .ok()
            .map(|t| t.trim().to_owned())
            .filter(|t| valid_token(t))
    }

    /// A new token: every fotela paired with the old one must be paired again.
    pub fn reset_token(models: &Path) -> Result<Identity, String> {
        // The old token may be what cannot be read.
        let (key, certificate) = match Identity::load_or_make(models) {
            Ok(identity) => (identity.key, identity.certificate),
            Err(why) => Identity::kept(models)?.ok_or(why)?,
        };
        let token = new_token()?;
        write_private(&Identity::folder(models).join("token"), token.as_bytes())?;
        Ok(Identity { key, certificate, token })
    }

    /// What an administrator gives fotela to pair it.
    pub fn code(&self) -> String {
        self.code_for(&self.token)
    }

    /// The same with another token: a household's, on a shared helper.
    pub fn code_for(&self, token: &str) -> String {
        let fingerprint: String = Sha256::digest(&self.certificate).iter().map(|b| format!("{b:02x}")).collect();
        format!("{CODE_PREFIX}.{token}.{fingerprint}")
    }

    pub(crate) fn config(&self) -> Result<ServerConfig, String> {
        #[allow(
            deprecated,
            reason = "ring is the approved provider; the deprecation only steers to aws-lc-rs"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key.clone()));
        ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .and_then(|b| {
                b.with_no_client_auth()
                    .with_single_cert(vec![CertificateDer::from(self.certificate.clone())], key)
            })
            .map_err(|e| format!("the key and certificate cannot be used: {e}"))
    }
}

fn unreadable(models: &Path, name: &str, why: &std::io::Error) -> String {
    let dir = Identity::folder(models);
    format!(
        "{}: {why}: put it back from a copy, or remove {} to start again, after which every fotela is paired again",
        dir.join(name).display(),
        dir.display()
    )
}

fn valid_token(token: &str) -> bool {
    token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(crate) fn new_token() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random bytes for a token: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Opens `path` to be written from its start, made for its owner only.
pub(crate) fn open_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Writes `bytes` to `path` whole, readable by its owner only.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let staged = path.with_extension("new");
    let written = open_private(&staged)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .and_then(|()| std::fs::rename(&staged, path));
    written.map_err(|e| format!("{}: {e}", path.display()))
}

/// Takes connections on `address` until the process is ended. `helper` is this program, run as
/// `serve --models <models>` for each connection.
pub fn listen(address: &str, models: &Path, helper: &Path) -> Result<(), String> {
    let identity = Identity::load_or_make(models)?;
    let config = Arc::new(identity.config()?);
    let listener = TcpListener::bind(address).map_err(|e| format!("cannot listen on {address}: {e}"))?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?;
    let mut out = std::io::stdout().lock();
    // Its own console: the operator gives the code to fotela's administrator.
    let _ = writeln!(out, "fotela-search: listening on {bound}");
    let _ = writeln!(out, "pairing code: {}", identity.code());
    let _ = out.flush();
    drop(out);
    let open = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            open.fetch_sub(1, Ordering::SeqCst);
            eprintln!("fotela-search: a connection was closed: {MAX_CONNECTIONS} are open already");
            continue;
        }
        let (config, open, models, helper) = (config.clone(), open.clone(), models.to_path_buf(), helper.to_path_buf());
        let spawned = std::thread::Builder::new().name("connection".into()).spawn(move || {
            let peer = stream.peer_addr().map(|a| a.to_string()).unwrap_or_default();
            if let Err(why) = connection(stream, config, &models, &helper) {
                eprintln!("fotela-search: {peer}: {why}");
            }
            open.fetch_sub(1, Ordering::SeqCst);
        });
        if spawned.is_err() {
            eprintln!("fotela-search: no thread for a connection");
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct First {
    pub(crate) token: String,
    #[serde(default)]
    low_priority: bool,
}

/// A socket whose reads and writes must all be done by `until`, when it is set: the handshake and
/// the token together, however slowly they are sent.
pub(crate) struct Socket {
    pub(crate) tcp: TcpStream,
    until: Option<Instant>,
}

impl Socket {
    fn left(&self) -> std::io::Result<()> {
        if let Some(until) = self.until {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            self.tcp.set_read_timeout(Some(left))?;
            self.tcp.set_write_timeout(Some(left))?;
        }
        Ok(())
    }
}

impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.left()?;
        self.tcp.read(buf)
    }
}

impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.left()?;
        self.tcp.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.tcp.flush()
    }
}

pub(crate) type Tls = BufReader<StreamOwned<ServerConnection, Socket>>;

/// The handshake and the first line, all within [`DEADLINE`]; no line when it is not one of ours.
pub(crate) fn begin(tcp: TcpStream, config: Arc<ServerConfig>) -> Result<(Tls, Option<First>), String> {
    let _ = tcp.set_nodelay(true);
    let tls = ServerConnection::new(config).map_err(|e| e.to_string())?;
    let socket = Socket {
        tcp,
        until: Some(Instant::now() + DEADLINE),
    };
    let mut stream = BufReader::new(StreamOwned::new(tls, socket));
    let first = read_line(&mut stream, MAX_FIRST).map_err(|why| format!("no token: {why}"))?;
    Ok((stream, serde_json::from_slice::<First>(&first).ok()))
}

/// The connection is served from now on: no deadline but for a write, and for a long silence.
pub(crate) fn served(stream: &mut Tls) -> Result<(), String> {
    let socket = &mut stream.get_mut().sock;
    socket.until = None;
    socket
        .tcp
        .set_read_timeout(Some(IDLE))
        .and_then(|()| socket.tcp.set_write_timeout(Some(DEADLINE)))
        .map_err(|e| e.to_string())
}

fn connection(tcp: TcpStream, config: Arc<ServerConfig>, models: &Path, helper: &Path) -> Result<(), String> {
    let (mut stream, first) = begin(tcp, config)?;
    let token = Identity::token(models).unwrap_or_default();
    let paired = !token.is_empty()
        && first
            .as_ref()
            .is_some_and(|f| bool::from(f.token.as_bytes().ct_eq(token.as_bytes())));
    let Some(first) = first.filter(|_| paired) else {
        let _ = answer(&mut stream, br#"{"error":"refused: not this helper's token"}"#);
        return Err("refused: not this helper's token".into());
    };
    let ready = format!("{{\"paired\":\"fotela-search {}\"}}", env!("CARGO_PKG_VERSION"));
    answer(&mut stream, ready.as_bytes())?;
    served(&mut stream)?;

    let mut command = Command::new(helper);
    command.arg("serve").arg("--models").arg(models);
    if first.low_priority {
        command.arg("--low-priority");
        #[cfg(windows)]
        {
            // The idle priority class, as fotela starts a helper there: the helper cannot lower
            // its own on Windows without unsafe code.
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0000_0040);
        }
    }
    let child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("the helper cannot be started: {e}"))?;
    let mut child = Ended(child);
    let (Some(mut to_child), Some(from_child)) = (child.0.stdin.take(), child.0.stdout.take()) else {
        return Err("the helper's pipes are missing".into());
    };
    // Answers are read by a thread of their own, so that a connection closed while the helper
    // works (a search on the other side cut in) ends it at once, not when it answers.
    let (lines, answers) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut from_child = BufReader::new(from_child);
        loop {
            let line = read_line(&mut from_child, MAX_ANSWER);
            let last = line.is_err();
            if lines.send(line).is_err() || last {
                return;
            }
        }
    });
    loop {
        let request = match read_line(&mut stream, crate::MAX_REQUEST_LINE) {
            Ok(line) => line,
            // Closed, idle too long, or cut short: the connection ends here.
            Err(_) => return Ok(()),
        };
        let bytes = serde_json::from_slice::<serde_json::Value>(&request)
            .ok()
            .and_then(|r| r.get("bytes").and_then(serde_json::Value::as_u64))
            .unwrap_or(0);
        if bytes > (crate::MAX_SIDE * crate::MAX_SIDE * 3) as u64 {
            let _ = answer(&mut stream, br#"{"error":"a request announces more bytes than any photo"}"#);
            return Ok(());
        }
        let mut body = vec![0u8; bytes as usize];
        if stream.read_exact(&mut body).is_err() {
            return Ok(());
        }
        let given = to_child
            .write_all(&request)
            .and_then(|()| to_child.write_all(&body))
            .and_then(|()| to_child.flush());
        if given.is_err() {
            let _ = answer(&mut stream, br#"{"error":"fotela-search failed on this request"}"#);
            return Ok(());
        }
        // A download's progress lines come before its answer: each is passed on as it comes.
        loop {
            let answered = loop {
                match answers.recv_timeout(WATCH) {
                    Ok(line) => break line,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break Err("ended".into()),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) if closed(&stream.get_ref().sock.tcp) => {
                        return Ok(());
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
            };
            match answered {
                Ok(line) => {
                    answer(&mut stream, line.trim_ascii_end())?;
                    if !line.starts_with(br#"{"progress":"#) {
                        break;
                    }
                }
                Err(_) => {
                    // The child ended on this request: it is said, and the connection ends.
                    let _ = answer(&mut stream, br#"{"error":"fotela-search failed on this request"}"#);
                    return Ok(());
                }
            }
        }
    }
}

/// Whether the other side closed `tcp`; nothing is read from it.
pub(crate) fn closed(tcp: &TcpStream) -> bool {
    if tcp.set_nonblocking(true).is_err() {
        return false;
    }
    let peeked = tcp.peek(&mut [0u8; 1]);
    let _ = tcp.set_nonblocking(false);
    match peeked {
        Ok(0) => true,
        Ok(_) => false,
        Err(e) => !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted),
    }
}

/// The child, ended when the connection is.
pub(crate) struct Ended(pub(crate) Child);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(crate) fn answer(stream: &mut Tls, line: &[u8]) -> Result<(), String> {
    let tls = stream.get_mut();
    tls.write_all(line)
        .and_then(|()| tls.write_all(b"\n"))
        .and_then(|()| tls.flush())
        .map_err(|e| format!("the connection was lost: {e}"))
}

/// One line, its newline included, of at most `max` bytes.
pub(crate) fn read_line(stream: &mut impl BufRead, max: u64) -> Result<Vec<u8>, String> {
    let mut line = Vec::new();
    match stream.take(max).read_until(b'\n', &mut line) {
        Ok(_) if line.last() == Some(&b'\n') => Ok(line),
        Ok(0) => Err("closed".into()),
        Ok(_) => Err("a line cut short or too long".into()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_is_seen_closed_only_once_the_other_side_closed_it_and_nothing_is_read() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        assert!(!closed(&server));
        (&client).write_all(b"x").unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(!closed(&server), "data waiting is not a close");
        client.shutdown(std::net::Shutdown::Write).unwrap();
        // The byte sent is still there to be read, so the close is not seen before it is.
        let mut byte = [0u8; 1];
        (&server).read_exact(&mut byte).unwrap();
        let began = Instant::now();
        while !closed(&server) {
            assert!(began.elapsed() < Duration::from_secs(5), "never seen closed");
            std::thread::sleep(Duration::from_millis(10));
        }
        // Blocking again for the reads that follow.
        server.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        assert_eq!((&server).read(&mut byte).unwrap(), 0);
    }

    /// A download's progress comes through the front line by line as the helper writes it, and a
    /// download cancelled there ends the helper's process for that connection.
    #[cfg(unix)]
    #[test]
    fn a_downloads_progress_is_passed_on_as_it_comes_and_a_cancel_ends_its_helper() {
        use fotela_media::remote::Pairing;
        use fotela_media::search::{Cancel, SearchHelper};
        use std::os::unix::fs::PermissionsExt;
        let models = tempfile::tempdir().unwrap();
        let dir = models.path().to_path_buf();
        // A helper that says how far it has come three times, waits while `hold` is there, and
        // writes its pid down.
        let script = format!(
            r#"#!/usr/bin/perl
$| = 1;
open(my $p, '>', '{dir}/pid') or die; print $p $$; close $p;
while (my $line = <STDIN>) {{
  for my $done (0, 5, 10) {{
    print qq({{"progress":{{"done":$done,"total":10}}}}\n);
    select(undef, undef, undef, 0.2);
    select(undef, undef, undef, 0.05) while -e '{dir}/hold';
  }}
  print qq({{"downloaded":"eg2","identity":"eg2-1"}}\n);
}}
"#,
            dir = dir.display()
        );
        let helper = dir.join("helper");
        std::fs::write(&helper, script).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let address = {
            let probe = TcpListener::bind("127.0.0.1:0").unwrap();
            probe.local_addr().unwrap().to_string()
        };
        let code = Identity::load_or_make(&dir).unwrap().code();
        let (at, from) = (address.clone(), dir.clone());
        std::thread::spawn(move || listen(&at, &from, &helper));
        let began = Instant::now();
        while TcpStream::connect(&address).is_err() {
            assert!(began.elapsed() < Duration::from_secs(5), "the front does not listen");
            std::thread::sleep(Duration::from_millis(20));
        }
        let remote = SearchHelper::remote(Pairing::new(&address, &code).unwrap(), Path::new("/unused"));

        let mut seen = Vec::new();
        let identity = remote
            .download("eg2", &Cancel::default(), &mut |done, _| seen.push((done, Instant::now())))
            .unwrap();
        assert_eq!(identity, "eg2-1");
        assert_eq!(seen.iter().map(|(done, _)| *done).collect::<Vec<_>>(), [0, 5, 10]);
        assert!(
            seen[2].1.duration_since(seen[0].1) >= Duration::from_millis(300),
            "each line as it comes, not all at the end"
        );

        std::fs::write(dir.join("hold"), "").unwrap();
        let cancel = Cancel::default();
        let (by, helper_pid) = (cancel.clone(), dir.join("pid"));
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            let pid = std::fs::read_to_string(&helper_pid).unwrap();
            by.cancel();
            pid
        });
        let failure = remote.download("eg2", &cancel, &mut |_, _| {}).unwrap_err();
        assert_eq!(failure.message, "the download was cancelled");
        let pid = canceller.join().unwrap();
        let began = Instant::now();
        while std::process::Command::new("kill")
            .args(["-0", &pid])
            .status()
            .is_ok_and(|s| s.success())
        {
            assert!(
                began.elapsed() < Duration::from_secs(5),
                "the helper for that connection still runs"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn programs_that_make_the_identity_at_the_same_moment_have_the_same_one() {
        for _ in 0..5 {
            let dir = tempfile::tempdir().unwrap();
            let codes: Vec<String> = std::thread::scope(|s| {
                let made: Vec<_> = (0..8)
                    .map(|_| s.spawn(|| Identity::load_or_make(dir.path()).unwrap().code()))
                    .collect();
                made.into_iter().map(|t| t.join().unwrap()).collect()
            });
            let kept = Identity::load_or_make(dir.path()).unwrap().code();
            assert!(codes.iter().all(|c| *c == kept), "a code that is not the helper's");
        }
    }

    #[test]
    fn an_identity_that_cannot_be_read_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let remote = Identity::folder(dir.path());
        let code = || Identity::load_or_make(dir.path()).map(|i| i.code());
        let first = code().unwrap();
        let (token, aside) = (remote.join("token"), remote.join("aside"));
        // Somebody may be paired with it: by its own token, or as a household of a shared helper.
        for household in [false, true] {
            if household {
                crate::households::add(dir.path(), "one").unwrap();
                std::fs::rename(&token, remote.join("token.aside")).unwrap();
            }
            for name in ["key.der", "certificate.der"] {
                let file = remote.join(name);
                std::fs::rename(&file, &aside).unwrap();
                assert!(code().unwrap_err().contains(name), "{name} is gone");
                assert!(Identity::reset_token(dir.path()).is_err(), "{name} is gone");
                // There, but not to be read.
                std::fs::create_dir(&file).unwrap();
                assert!(code().unwrap_err().contains(name), "{name} cannot be read");
                std::fs::remove_dir(&file).unwrap();
                std::fs::rename(&aside, &file).unwrap();
            }
        }
        std::fs::rename(remote.join("token.aside"), &token).unwrap();
        assert_eq!(code().unwrap(), first);
    }
    #[test]
    fn a_first_start_that_was_killed_before_the_certificate_was_written_is_done_again() {
        let dir = tempfile::tempdir().unwrap();
        let first = Identity::load_or_make(dir.path()).unwrap().code();
        for name in ["certificate.der", "token"] {
            std::fs::remove_file(Identity::folder(dir.path()).join(name)).unwrap();
        }
        assert_ne!(Identity::load_or_make(dir.path()).unwrap().code(), first);
    }
    #[test]
    fn a_token_that_is_lost_is_made_again_by_a_reset_and_the_certificate_stays() {
        let dir = tempfile::tempdir().unwrap();
        let certificate = |code: String| code.rsplit('.').next().unwrap().to_owned();
        let first = Identity::load_or_make(dir.path()).unwrap().code();
        std::fs::remove_file(Identity::folder(dir.path()).join("token")).unwrap();
        let why = Identity::load_or_make(dir.path()).err().unwrap();
        assert!(why.contains("pair --reset"), "{why}");
        let reset = Identity::reset_token(dir.path()).unwrap().code();
        assert_ne!(reset, first);
        assert_eq!(certificate(reset.clone()), certificate(first));
        assert_eq!(Identity::load_or_make(dir.path()).unwrap().code(), reset);
    }
    #[test]
    fn the_identity_is_made_once_kept_private_and_a_reset_changes_only_the_token() {
        let dir = tempfile::tempdir().unwrap();
        let first = Identity::load_or_make(dir.path()).unwrap();
        let again = Identity::load_or_make(dir.path()).unwrap();
        assert_eq!(first.code(), again.code());
        let code = first.code();
        let parts: Vec<&str> = code.split('.').collect();
        assert_eq!((parts.len(), parts[0], parts[1].len(), parts[2].len()), (3, "fs1", 32, 64));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for name in ["key.der", "certificate.der", "token"] {
                let mode = std::fs::metadata(dir.path().join("remote").join(name))
                    .unwrap()
                    .permissions()
                    .mode();
                assert_eq!(mode & 0o077, 0, "{name} is its owner's only");
            }
        }
        let reset = Identity::reset_token(dir.path()).unwrap();
        let reset_code = reset.code();
        let reset_parts: Vec<&str> = reset_code.split('.').collect();
        assert_ne!(reset_parts[1], parts[1], "a new token");
        assert_eq!(reset_parts[2], parts[2], "the same certificate");
        assert_eq!(Identity::load_or_make(dir.path()).unwrap().code(), reset_code);
    }
}

//! `db/places/` in the cache folder: the published border files fotela names a
//! photo's place with, one `<id>.db` each. A cache, like the index: not truth,
//! not backed up; lost, the file is downloaded again.
//!
//! Only an administrator's request downloads: nothing here runs otherwise. A
//! file comes gzipped from its fixed address over HTTPS, is checked against its
//! size and SHA-256 as it is unpacked, and gets its name only once every check
//! passed. The certificates are checked against the system's own store; the
//! hash, not the host, decides what is installed.

use crate::fsutil::{create_dirs, io_err, remove_optional, sync_dir};
use crate::s3::system_roots;
use crate::{Result, StoreError};
use flate2::read::GzDecoder;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};

/// Connecting gives up after this long.
const CONNECT: Duration = Duration::from_secs(30);
/// A transfer that sends nothing for this long is given up.
const STALL: Duration = Duration::from_secs(60);
/// Redirects followed (GitHub sends a release file on to its download host).
const REDIRECTS: u32 = 5;
/// The name no file has, for an id that is not one: the space keeps it out of the list.
const NO_FILE: &str = "not an id.db";

const NOT_PUBLISHED: &str = "the downloaded file is not the published one";
const CANNOT_UNPACK: &str = "the downloaded file cannot be unpacked";

/// One published border file: where it is and what it must be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacesFile {
    /// Letters, digits, '.' and '-': also the name it gets in the folder.
    pub id: String,
    pub url: String,
    /// Of the gzipped file, which is what is downloaded.
    pub size: u64,
    /// Of the gzipped file, 64 lower-case hex digits.
    pub sha256: String,
    /// Bytes once unpacked.
    pub unpacked: u64,
}

/// Why a file was not installed.
#[derive(Debug, PartialEq, Eq)]
pub enum InstallError {
    Cancelled,
    /// The text is shown to an administrator.
    Failed(String),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::Cancelled => f.write_str("the download was cancelled"),
            InstallError::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for InstallError {}

/// Where the files come from: an HTTPS client and the certificates it trusts.
pub struct PlacesSource {
    agent: ureq::Agent,
}

impl PlacesSource {
    /// The system's own certificate store (the macOS keychain, Windows', the Linux CA bundle).
    pub fn system() -> std::result::Result<PlacesSource, String> {
        Ok(PlacesSource::with_roots(system_roots("the download's")?, STALL))
    }

    /// A source trusting only `certificates` (DER), giving a transfer up after `stall` without
    /// a byte.
    pub fn trusting(certificates: Vec<Vec<u8>>, stall: Duration) -> PlacesSource {
        let roots = certificates.iter().map(|c| Certificate::from_der(c).to_owned()).collect();
        PlacesSource::with_roots(roots, stall)
    }

    fn with_roots(roots: Vec<Certificate<'static>>, stall: Duration) -> PlacesSource {
        #[allow(
            deprecated,
            reason = "ring is the approved provider; the deprecation only steers to aws-lc-rs"
        )]
        let mut provider = rustls::crypto::ring::default_provider();
        // TLS 1.3 only, as everywhere in fotela.
        provider.cipher_suites.retain(|suite| suite.tls13().is_some());
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::Specific(Arc::new(roots)))
            .unversioned_rustls_crypto_provider(Arc::new(provider))
            .build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(true)
            .max_redirects(REDIRECTS)
            .timeout_connect(Some(CONNECT))
            .timeout_per_read(Some(stall))
            .timeout_recv_response(Some(stall))
            .user_agent(concat!("fotela/", env!("CARGO_PKG_VERSION")))
            .build();
        PlacesSource {
            agent: config.new_agent(),
        }
    }

    /// The body of `file.url`, which must be `file.size` bytes long when it says how long it is.
    fn open(&self, file: &PlacesFile) -> std::result::Result<impl Read + use<>, InstallError> {
        let response = self.agent.get(&file.url).call().map_err(|e| failed_download(said(&e)))?;
        let body = response.into_body();
        if let Some(length) = body.content_length()
            && length != file.size
        {
            return Err(InstallError::Failed(NOT_PUBLISHED.into()));
        }
        Ok(body.into_reader())
    }
}

/// What a failed request is told, without the address's query (a download host's signed
/// address is long and says nothing to a person).
fn said(error: &ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(code) => format!("the server answered {code}"),
        ureq::Error::RequireHttpsOnly(_) => "it was sent to an address that is not https".into(),
        ureq::Error::Timeout(_) => "the server stopped answering".into(),
        ureq::Error::TooManyRedirects => "it was sent on too many times".into(),
        other => other.to_string(),
    }
}

/// [`said`], for an error met while the body was read.
fn said_reading(error: &std::io::Error) -> String {
    if let Some(inner) = error.get_ref().and_then(|e| e.downcast_ref::<ureq::Error>()) {
        return said(inner);
    }
    match error.kind() {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => "the server stopped answering".into(),
        _ => error.to_string(),
    }
}

fn failed_download(why: String) -> InstallError {
    InstallError::Failed(format!("the download failed: {why}"))
}

fn not_written(error: std::io::Error) -> InstallError {
    InstallError::Failed(format!("the file could not be written: {error}"))
}

/// [`not_written`] for the helpers of this crate, whose errors name the path.
fn not_written_store(error: StoreError) -> InstallError {
    match error {
        StoreError::Io { source, .. } => not_written(source),
        other => InstallError::Failed(format!("the file could not be written: {other}")),
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

#[derive(Clone)]
pub struct PlacesFolder {
    dir: PathBuf,
    flush: bool,
}

impl PlacesFolder {
    /// The folder `<cache_dir>/db/places/`.
    pub fn in_cache(cache_dir: &Path, flush: bool) -> Self {
        Self {
            dir: cache_dir.join("db").join("places"),
            flush,
        }
    }

    /// The ids of the files there, sorted. An absent folder is none. Only plain files named
    /// `<id>.db` with a valid id count.
    pub fn installed(&self) -> Result<Vec<String>> {
        let mut ids: Vec<String> = self
            .plain_files()?
            .iter()
            .filter_map(|name| name.strip_suffix(".db"))
            .filter(|id| valid_id(id))
            .map(str::to_owned)
            .collect();
        ids.sort();
        Ok(ids)
    }

    /// Where the file `id` is, for the reader that opens it read-only, and for nothing else.
    /// An id that is not one gets a path at which no file is installed.
    pub fn for_reader(&self, id: &str) -> PathBuf {
        if valid_id(id) {
            self.dir.join(format!("{id}.db"))
        } else {
            self.dir.join(NO_FILE)
        }
    }

    /// Bytes the file `id` takes on the disk.
    pub fn size(&self, id: &str) -> Result<u64> {
        let path = self.path_of(id)?;
        Ok(fs::metadata(&path).map_err(io_err(&path))?.len())
    }

    /// Removes the file `id`; one that is not there is fine.
    pub fn remove(&self, id: &str) -> Result<()> {
        if remove_optional(&self.path_of(id)?)? && self.flush {
            sync_dir(&self.dir)?;
        }
        Ok(())
    }

    /// Removes what an interrupted download left (`*.part`). Asked once when the server starts.
    pub fn tidy(&self) -> Result<()> {
        for name in self.plain_files()? {
            if name.ends_with(".part") {
                remove_optional(&self.dir.join(name))?;
            }
        }
        Ok(())
    }

    /// Downloads `file` from its address. `progress` is told the gzipped bytes read so far;
    /// false from it stops the download.
    pub fn install(
        &self,
        file: &PlacesFile,
        source: &PlacesSource,
        progress: &mut dyn FnMut(u64) -> bool,
    ) -> std::result::Result<(), InstallError> {
        let mut body = source.open(file)?;
        self.install_from(file, &mut body, progress)
    }

    /// As `install`, from bytes already at hand.
    pub fn install_from(
        &self,
        file: &PlacesFile,
        from: &mut dyn Read,
        progress: &mut dyn FnMut(u64) -> bool,
    ) -> std::result::Result<(), InstallError> {
        if !valid_id(&file.id) {
            return Err(InstallError::Failed(
                "the file could not be written: its name is not a plain one".into(),
            ));
        }
        create_dirs(&self.dir, self.flush).map_err(not_written_store)?;
        let part = self.dir.join(format!("{}.db.part", file.id));
        let result = (|| {
            let mut out = File::create(&part).map_err(not_written)?;
            unpack_checked(file, from, &mut out, progress)?;
            if self.flush {
                out.sync_all().map_err(not_written)?;
            }
            drop(out);
            fs::rename(&part, self.for_reader(&file.id)).map_err(not_written)?;
            if self.flush {
                sync_dir(&self.dir).map_err(not_written_store)?;
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result
    }

    fn path_of(&self, id: &str) -> Result<PathBuf> {
        if !valid_id(id) {
            return Err(StoreError::BadKey(id.to_owned()));
        }
        Ok(self.for_reader(id))
    }

    /// The names of the plain files in the folder; a symbolic link is not one.
    fn plain_files(&self) -> Result<Vec<String>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io_err(&self.dir)(e)),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(io_err(&self.dir))?;
            if entry.file_type().map_err(io_err(&self.dir))?.is_file()
                && let Some(name) = entry.file_name().to_str()
            {
                names.push(name.to_owned());
            }
        }
        Ok(names)
    }
}

/// The path is never shown: `{:?}` prints `PlacesFolder`.
impl std::fmt::Debug for PlacesFolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PlacesFolder")
    }
}

/// Unpacks the gzipped bytes of `from` into `out`, and checks both against what `file` says.
fn unpack_checked(
    file: &PlacesFile,
    from: &mut dyn Read,
    out: &mut File,
    progress: &mut dyn FnMut(u64) -> bool,
) -> std::result::Result<(), InstallError> {
    let mut counted = Counted {
        inner: from,
        done: 0,
        size: file.size,
        hash: ring::digest::Context::new(&ring::digest::SHA256),
        progress,
        stopped: None,
    };
    let mut buffer = vec![0u8; 64 * 1024];
    let mut unpacked = 0u64;
    let mut unpacks = true;
    {
        let mut decoder = GzDecoder::new(&mut counted);
        loop {
            let n = match decoder.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => {
                    unpacks = false;
                    break;
                }
            };
            unpacked += n as u64;
            // Before it is written: a small file must not be able to fill the disk.
            if unpacked > file.unpacked {
                return Err(counted
                    .stopped
                    .take()
                    .unwrap_or_else(|| InstallError::Failed(NOT_PUBLISHED.into())));
            }
            out.write_all(&buffer[..n]).map_err(not_written)?;
        }
    }
    // What follows the gzip stream, or what a stream that does not unpack left unread, counts too.
    while counted.stopped.is_none() {
        match counted.read(&mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    if let Some(why) = counted.stopped.take() {
        return Err(why);
    }
    let hex: String = counted.hash.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
    // Size and hash first: a file that was changed or cut short is not the published one,
    // whether or not it unpacks.
    if counted.done != file.size || hex != file.sha256 {
        return Err(InstallError::Failed(NOT_PUBLISHED.into()));
    }
    if !unpacks {
        return Err(InstallError::Failed(CANNOT_UNPACK.into()));
    }
    if unpacked != file.unpacked {
        return Err(InstallError::Failed(NOT_PUBLISHED.into()));
    }
    Ok(())
}

/// The gzipped bytes as they are read: counted, hashed, told to `progress`, and stopped at the
/// first byte too many.
struct Counted<'a> {
    inner: &'a mut dyn Read,
    done: u64,
    size: u64,
    hash: ring::digest::Context,
    progress: &'a mut dyn FnMut(u64) -> bool,
    /// Why reading stopped, when it was not the gzip stream that failed.
    stopped: Option<InstallError>,
}

impl Read for Counted<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.stopped.is_some() {
            return Err(std::io::Error::other("stopped"));
        }
        let most = (self.size - self.done).saturating_add(1).min(buffer.len() as u64) as usize;
        let n = match self.inner.read(&mut buffer[..most]) {
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => return Err(e),
            Err(e) => {
                self.stopped = Some(failed_download(said_reading(&e)));
                return Err(std::io::Error::other("stopped"));
            }
        };
        self.done += n as u64;
        self.hash.update(&buffer[..n]);
        if self.done > self.size {
            self.stopped = Some(InstallError::Failed(NOT_PUBLISHED.into()));
        } else if n > 0 && !(self.progress)(self.done) {
            self.stopped = Some(InstallError::Cancelled);
        }
        if self.stopped.is_some() {
            return Err(std::io::Error::other("stopped"));
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::Mutex;

    /// What the test's server sends for a path: the status line's code, headers, and the body
    /// (with `stall`, it sends the first half and then waits, holding the connection).
    #[derive(Clone)]
    struct Reply {
        code: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        length: Option<usize>,
        stall: bool,
    }

    fn ok(body: &[u8]) -> Reply {
        Reply {
            code: 200,
            headers: vec![],
            body: body.to_vec(),
            length: Some(body.len()),
            stall: false,
        }
    }

    fn sent(to: String) -> Reply {
        Reply {
            code: 302,
            headers: vec![("location".into(), to)],
            ..ok(b"")
        }
    }

    /// An HTTPS server on localhost with a certificate of its own, answering each path from
    /// `replies`; its port, its certificate, and the paths asked for.
    struct Server {
        port: u16,
        certificate: Vec<u8>,
        asked: Arc<Mutex<Vec<String>>>,
    }

    fn server(replies: Vec<(&'static str, Reply)>) -> Server {
        server_with(|_| replies)
    }

    /// [`server`], its replies made knowing its port.
    fn server_with(replies: impl FnOnce(u16) -> Vec<(&'static str, Reply)>) -> Server {
        let key = rcgen::KeyPair::generate().unwrap();
        let params = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        let cert = params.self_signed(&key).unwrap();
        let certificate = cert.der().to_vec();
        #[allow(deprecated, reason = "the provider the client uses")]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                rustls::pki_types::PrivateKeyDer::Pkcs8(key.serialize_der().into()),
            )
            .unwrap();
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let replies = replies(port);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let config = config.clone();
                let replies = replies.clone();
                let seen = seen.clone();
                std::thread::spawn(move || {
                    let connection = rustls::ServerConnection::new(config).unwrap();
                    let mut tls = rustls::StreamOwned::new(connection, stream);
                    let mut reader = BufReader::new(&mut tls);
                    let mut first = String::new();
                    if reader.read_line(&mut first).is_err() {
                        return;
                    }
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).is_err() || line == "\r\n" || line.is_empty() {
                            break;
                        }
                    }
                    let path = first.split_whitespace().nth(1).unwrap_or("").to_owned();
                    seen.lock().unwrap().push(path.clone());
                    let reply = replies
                        .iter()
                        .find(|(p, _)| *p == path)
                        .map(|(_, r)| r.clone())
                        .unwrap_or(Reply { code: 404, ..ok(b"") });
                    let mut head = format!("HTTP/1.1 {} X\r\nconnection: close\r\n", reply.code);
                    for (name, value) in &reply.headers {
                        head.push_str(&format!("{name}: {value}\r\n"));
                    }
                    if let Some(length) = reply.length {
                        head.push_str(&format!("content-length: {length}\r\n"));
                    }
                    head.push_str("\r\n");
                    let _ = tls.write_all(head.as_bytes());
                    if reply.stall {
                        let _ = tls.write_all(&reply.body[..reply.body.len() / 2]);
                        let _ = tls.flush();
                        std::thread::sleep(Duration::from_secs(10));
                        return;
                    }
                    let _ = tls.write_all(&reply.body);
                    let _ = tls.flush();
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                });
            }
        });
        Server {
            port,
            certificate,
            asked,
        }
    }

    impl Server {
        fn source(&self) -> PlacesSource {
            PlacesSource::trusting(vec![self.certificate.clone()], Duration::from_secs(1))
        }
        fn address(&self, path: &str) -> String {
            format!("https://localhost:{}{path}", self.port)
        }
    }

    const BORDERS: &[u8] = b"the borders of everywhere, as if it were an SQLite file of them";

    fn gzipped(bytes: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    }

    /// What is published for `gz`, which unpacks to `unpacked` bytes.
    fn published(url: String, gz: &[u8], unpacked: usize) -> PlacesFile {
        let sha256 = ring::digest::digest(&ring::digest::SHA256, gz)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        PlacesFile {
            id: "borders-2026.1".into(),
            url,
            size: gz.len() as u64,
            sha256,
            unpacked: unpacked as u64,
        }
    }

    fn folder() -> (tempfile::TempDir, PlacesFolder) {
        let cache = tempfile::tempdir().unwrap();
        let folder = PlacesFolder::in_cache(cache.path(), true);
        (cache, folder)
    }

    /// Every name in the folder.
    fn names(folder: &PlacesFolder) -> Vec<String> {
        match fs::read_dir(&folder.dir) {
            Ok(entries) => entries.map(|e| e.unwrap().file_name().into_string().unwrap()).collect(),
            Err(_) => Vec::new(),
        }
    }

    fn from_bytes(folder: &PlacesFolder, file: &PlacesFile, mut bytes: &[u8]) -> std::result::Result<(), InstallError> {
        folder.install_from(file, &mut bytes, &mut |_| true)
    }

    fn failed(why: &str) -> InstallError {
        InstallError::Failed(why.into())
    }

    #[test]
    fn a_download_that_is_sent_on_is_followed() {
        let gz = gzipped(BORDERS);
        let server = server_with(|port| {
            vec![
                ("/borders.gz", sent(format!("https://localhost:{port}/store/b"))),
                ("/store/b", ok(&gz)),
            ]
        });
        let file = published(server.address("/borders.gz"), &gz, BORDERS.len());
        let (_cache, folder) = folder();
        let mut seen = Vec::new();
        folder
            .install(&file, &server.source(), &mut |done| {
                seen.push(done);
                true
            })
            .unwrap();
        assert_eq!(*server.asked.lock().unwrap(), ["/borders.gz", "/store/b"]);
        assert_eq!(fs::read(folder.for_reader(&file.id)).unwrap(), BORDERS);
        assert_eq!(names(&folder), ["borders-2026.1.db"]);
        assert_eq!(folder.installed().unwrap(), ["borders-2026.1"]);
        assert_eq!(folder.size(&file.id).unwrap(), BORDERS.len() as u64);
        assert_eq!(seen.last(), Some(&file.size));
        folder.remove(&file.id).unwrap();
        folder.remove(&file.id).unwrap();
        assert!(folder.installed().unwrap().is_empty());
    }

    #[test]
    fn a_download_is_never_sent_on_to_plain_http() {
        let server = server(vec![("/borders.gz", sent("http://localhost:1/b".into()))]);
        let file = published(server.address("/borders.gz"), &gzipped(BORDERS), BORDERS.len());
        let (_cache, folder) = folder();
        let why = folder.install(&file, &server.source(), &mut |_| true).unwrap_err();
        assert_eq!(
            why,
            failed("the download failed: it was sent to an address that is not https")
        );
        assert!(names(&folder).is_empty());
    }

    #[test]
    fn a_file_with_other_bytes_is_not_installed() {
        let gz = gzipped(BORDERS);
        let file = published(String::new(), &gz, BORDERS.len());
        let (_cache, folder) = folder();
        // A byte of the gzip header's time: it still unpacks, so only the hash can tell.
        let mut other = gz.clone();
        other[4] ^= 1;
        // And one that no longer unpacks.
        let mut broken = gz.clone();
        broken[0] ^= 1;
        let short = &gz[..gz.len() - 1];
        let long = [gz.as_slice(), b"x"].concat();
        for bytes in [&other, &broken, short, &long] {
            assert_eq!(from_bytes(&folder, &file, bytes), Err(failed(NOT_PUBLISHED)));
            assert!(names(&folder).is_empty());
        }
        // The published bytes, which are not gzip.
        let plain = published(String::new(), BORDERS, BORDERS.len());
        assert_eq!(from_bytes(&folder, &plain, BORDERS), Err(failed(CANNOT_UNPACK)));
        assert!(names(&folder).is_empty());
        // More of them than the unpacker reads before it gives up: the rest is still read, so
        // that the size and the hash are of the whole file.
        let large = vec![7u8; 200_000];
        let plain = published(String::new(), &large, large.len());
        assert_eq!(from_bytes(&folder, &plain, &large), Err(failed(CANNOT_UNPACK)));
        assert!(names(&folder).is_empty());

        // A server that says another length, and one that says none and sends more.
        let unsaid = Reply {
            length: None,
            ..ok(&long)
        };
        let server = server(vec![("/long", ok(&long)), ("/unsaid", unsaid), ("/short", ok(short))]);
        for path in ["/long", "/unsaid", "/short"] {
            let file = PlacesFile {
                url: server.address(path),
                ..file.clone()
            };
            let why = folder.install(&file, &server.source(), &mut |_| true);
            assert_eq!(why, Err(failed(NOT_PUBLISHED)), "{path}");
            assert!(names(&folder).is_empty());
        }
        let gone = PlacesFile {
            url: server.address("/gone"),
            ..file.clone()
        };
        let why = folder.install(&gone, &server.source(), &mut |_| true);
        assert_eq!(why, Err(failed("the download failed: the server answered 404")));
    }

    #[test]
    fn a_cancelled_download_leaves_nothing() {
        let gz = gzipped(BORDERS);
        let server = server(vec![("/borders.gz", ok(&gz))]);
        let file = published(server.address("/borders.gz"), &gz, BORDERS.len());
        let (_cache, folder) = folder();
        let why = folder.install(&file, &server.source(), &mut |_| false);
        assert_eq!(why, Err(InstallError::Cancelled));
        assert!(names(&folder).is_empty());
    }

    #[test]
    fn a_file_that_unpacks_to_more_than_published_is_refused() {
        let zeros = vec![0u8; 4 << 20];
        let gz = gzipped(&zeros);
        let (_cache, folder) = folder();
        for unpacked in [1000, zeros.len() - 1, zeros.len() + 1] {
            let file = published(String::new(), &gz, unpacked);
            assert_eq!(from_bytes(&folder, &file, &gz), Err(failed(NOT_PUBLISHED)));
            assert!(names(&folder).is_empty());
        }
        // It stops at the first byte too many, not after unpacking everything.
        let mut stored = GzEncoder::new(Vec::new(), Compression::none());
        stored.write_all(&zeros).unwrap();
        let stored = stored.finish().unwrap();
        let file = published(String::new(), &stored, 1000);
        let mut read = 0;
        let why = folder.install_from(&file, &mut stored.as_slice(), &mut |done| {
            read = done;
            true
        });
        assert_eq!(why, Err(failed(NOT_PUBLISHED)));
        assert!(read < file.size / 4, "{read} of {}", file.size);
    }

    #[test]
    fn a_download_that_fails_leaves_the_file_that_was_there() {
        let old = gzipped(b"the older borders");
        let (_cache, folder) = folder();
        let older = published(String::new(), &old, b"the older borders".len());
        from_bytes(&folder, &older, &old).unwrap();

        let gz = gzipped(BORDERS);
        let file = published(String::new(), &gz, BORDERS.len());
        let cut = Reply {
            length: None,
            ..ok(&gz[..10])
        };
        let server = server(vec![("/borders.gz", cut)]);
        let short = PlacesFile {
            url: server.address("/borders.gz"),
            ..file.clone()
        };
        let why = folder.install(&short, &server.source(), &mut |_| true);
        assert_eq!(why, Err(failed(NOT_PUBLISHED)));
        assert_eq!(fs::read(folder.for_reader(&file.id)).unwrap(), b"the older borders");
        assert_eq!(names(&folder), ["borders-2026.1.db"]);

        // A whole one replaces it.
        from_bytes(&folder, &file, &gz).unwrap();
        assert_eq!(fs::read(folder.for_reader(&file.id)).unwrap(), BORDERS);
    }

    #[test]
    fn only_whole_files_with_a_plain_name_are_listed() {
        let (cache, folder) = folder();
        assert!(folder.installed().unwrap().is_empty());
        folder.tidy().unwrap();
        fs::create_dir_all(folder.dir.join("folder.db")).unwrap();
        for name in [
            "b-2.db",
            "a.1.db",
            "c.db.part",
            "with space.db",
            "under_score.db",
            "other",
            ".db",
        ] {
            fs::write(folder.dir.join(name), b"x").unwrap();
        }
        fs::write(cache.path().join("db").join("x.db"), b"x").unwrap();
        assert_eq!(folder.installed().unwrap(), ["a.1", "b-2"]);

        // An id that is not one reaches nothing outside the folder.
        assert!(folder.size("../x").is_err());
        assert!(folder.remove("../x").is_err());
        assert!(!folder.for_reader("../x").exists());
        let gz = gzipped(BORDERS);
        let file = PlacesFile {
            id: "../x".into(),
            ..published(String::new(), &gz, BORDERS.len())
        };
        assert!(from_bytes(&folder, &file, &gz).is_err());
        assert_eq!(fs::read(cache.path().join("db").join("x.db")).unwrap(), b"x");

        folder.tidy().unwrap();
        assert!(!folder.dir.join("c.db.part").exists());
        assert!(folder.dir.join("b-2.db").exists());
        assert_eq!(format!("{folder:?}"), "PlacesFolder");
    }

    #[test]
    fn a_download_that_stops_sending_is_given_up() {
        let gz = gzipped(BORDERS);
        let stuck = Reply { stall: true, ..ok(&gz) };
        let server = server(vec![("/borders.gz", stuck)]);
        let file = published(server.address("/borders.gz"), &gz, BORDERS.len());
        let (_cache, folder) = folder();
        let started = std::time::Instant::now();
        let why = folder.install(&file, &server.source(), &mut |_| true);
        assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
        assert_eq!(why, Err(failed("the download failed: the server stopped answering")));
        assert!(names(&folder).is_empty());
    }
}

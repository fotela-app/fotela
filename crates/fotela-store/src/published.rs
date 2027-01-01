//! A file fotela publishes at a fixed address, fetched only when an administrator asks: the border
//! files ([`crate::places`]) and the face models ([`crate::face_models`]).
//!
//! It comes gzipped over HTTPS, is checked against its size and SHA-256 as it is unpacked, and gets
//! its name only once every check passed. The certificates are checked against the system's own
//! store; the hash, not the host, decides what is installed.

use crate::fsutil::{create_dirs, io_err, remove_optional, sync_dir};
use crate::s3::system_roots;
use crate::{Result, StoreError};
use flate2::read::GzDecoder;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};

/// Connecting gives up after this long.
const CONNECT: Duration = Duration::from_secs(30);
/// A transfer that sends nothing for this long is given up.
const STALL: Duration = Duration::from_secs(60);
/// Redirects followed (GitHub sends a release file on to its download host).
const REDIRECTS: u32 = 5;

pub(crate) const NOT_PUBLISHED: &str = "the downloaded file is not the published one";
pub(crate) const CANNOT_UNPACK: &str = "the downloaded file cannot be unpacked";

/// One published file: where it is and what it must be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedFile {
    /// Letters, digits, '.' and '-'.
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
pub struct PublishedSource {
    agent: ureq::Agent,
}

impl PublishedSource {
    /// The system's own certificate store (the macOS keychain, Windows', the Linux CA bundle).
    pub fn system() -> std::result::Result<PublishedSource, String> {
        Ok(PublishedSource::with_roots(system_roots("the download's")?, STALL))
    }

    /// A source trusting only `certificates` (DER), giving a transfer up after `stall` without
    /// a byte.
    pub fn trusting(certificates: Vec<Vec<u8>>, stall: Duration) -> PublishedSource {
        let roots = certificates.iter().map(|c| Certificate::from_der(c).to_owned()).collect();
        PublishedSource::with_roots(roots, stall)
    }

    fn with_roots(roots: Vec<Certificate<'static>>, stall: Duration) -> PublishedSource {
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
        PublishedSource {
            agent: config.new_agent(),
        }
    }

    /// The body of `file.url`, which must be `file.size` bytes long when it says how long it is.
    pub(crate) fn open(&self, file: &PublishedFile) -> std::result::Result<impl Read + use<>, InstallError> {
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
pub(crate) fn not_written_store(error: StoreError) -> InstallError {
    match error {
        StoreError::Io { source, .. } => not_written(source),
        other => InstallError::Failed(format!("the file could not be written: {other}")),
    }
}

/// Writes what `from` unpacks to as `name` in `dir`, which is made if need be: beside it first, as
/// `<name>.part`, and under its name only once every check passed. `progress` is told the gzipped
/// bytes read so far; false from it stops the download.
pub(crate) fn install(
    file: &PublishedFile,
    dir: &Path,
    name: &str,
    flush: bool,
    from: &mut dyn Read,
    progress: &mut dyn FnMut(u64) -> bool,
) -> std::result::Result<(), InstallError> {
    create_dirs(dir, flush).map_err(not_written_store)?;
    let part = dir.join(format!("{name}.part"));
    let result = (|| {
        let mut out = File::create(&part).map_err(not_written)?;
        unpack_checked(file, from, &mut out, progress)?;
        if flush {
            out.sync_all().map_err(not_written)?;
        }
        drop(out);
        fs::rename(&part, dir.join(name)).map_err(not_written)?;
        if flush {
            sync_dir(dir).map_err(not_written_store)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// The names of the plain files in `dir`, none when it is not there; a symbolic link is not one.
pub(crate) fn plain_files(dir: &Path) -> Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err(dir)(e)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io_err(dir))?;
        if entry.file_type().map_err(io_err(dir))?.is_file()
            && let Some(name) = entry.file_name().to_str()
        {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

/// Removes what an interrupted download left in `dir` (`*.part`).
pub(crate) fn tidy(dir: &Path) -> Result<()> {
    for name in plain_files(dir)? {
        if name.ends_with(".part") {
            remove_optional(&dir.join(name))?;
        }
    }
    Ok(())
}

/// Unpacks the gzipped bytes of `from` into `out`, and checks both against what `file` says.
fn unpack_checked(
    file: &PublishedFile,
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

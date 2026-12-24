//! A search helper on another computer (OpenSpec `semantic-search`,
//! decision 10): the same requests and answers as over a local helper's
//! standard input and output, over TLS 1.3.
//!
//! The helper is known by its pairing: its address, its certificate's
//! SHA-256 and its token. No certificate authority is involved: the
//! certificate must be the paired one, and the handshake must be signed with
//! its key. The token is sent first on every connection; the helper reads
//! nothing else before it. The token is never printed: [`Pairing`]'s
//! `Debug` leaves it out.

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

/// How long connecting, the handshake and the token may take.
pub const CONNECT: Duration = Duration::from_secs(10);
/// The start of every pairing code, and of its version.
const CODE_PREFIX: &str = "fs1";
/// The name the helper's certificate is made for; it is not what is checked.
pub const CERTIFICATE_NAME: &str = "fotela-search";

/// Why a helper could not be used, when it is the connection's fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// It could not be reached, or the connection was lost.
    Unreachable,
    /// It answered, but is not the paired helper (another certificate) or refused the token.
    NotPaired,
    /// Not the connection's fault, nor the helper's: a search ended the request in flight, to be
    /// answered at normal priority. The request is asked again later.
    Cut,
}

/// A remote helper, as paired: where it is, its certificate's SHA-256 and its token.
#[derive(Clone, PartialEq, Eq)]
pub struct Pairing {
    address: String,
    fingerprint: [u8; 32],
    token: String,
}

impl std::fmt::Debug for Pairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the token.
        f.debug_struct("Pairing").field("address", &self.address).finish()
    }
}

impl Pairing {
    /// The helper at `address` (`host:port`), with the pairing `code` it printed.
    pub fn new(address: &str, code: &str) -> Result<Pairing, String> {
        let address = address.trim();
        if address.is_empty() || !address.contains(':') || address.chars().any(char::is_whitespace) {
            return Err("the address is not host:port".into());
        }
        let bad = || "this is not a pairing code of fotela-search".to_owned();
        let mut parts = code.trim().split('.');
        let (Some(CODE_PREFIX), Some(token), Some(fingerprint), None) = (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(bad());
        };
        Pairing::from_parts(address, token, fingerprint).map_err(|_| bad())
    }

    /// The pairing as kept: the address, the token and the fingerprint in hexadecimal.
    pub fn from_parts(address: &str, token: &str, fingerprint: &str) -> Result<Pairing, String> {
        let token_ok = token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
        let fingerprint = unhex(fingerprint).filter(|f| f.len() == 32).filter(|_| token_ok);
        let Some(fingerprint) = fingerprint else {
            return Err("the kept pairing cannot be read".into());
        };
        Ok(Pairing {
            address: address.to_owned(),
            fingerprint: fingerprint.try_into().expect("32 bytes"),
            token: token.to_owned(),
        })
    }

    /// The address, the token and the fingerprint in hexadecimal, to be kept.
    pub fn parts(&self) -> (&str, &str, String) {
        (&self.address, &self.token, hex(&self.fingerprint))
    }

    pub fn address(&self) -> &str {
        &self.address
    }
}

/// The code a helper prints for `token` and its certificate.
pub fn code(token: &str, certificate: &[u8]) -> String {
    format!("{CODE_PREFIX}.{token}.{}", hex(&Sha256::digest(certificate)))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// Accepts only the certificate whose SHA-256 is `fingerprint`, and a handshake signed with its key.
#[derive(Debug)]
struct Pinned {
    fingerprint: [u8; 32],
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if intermediates.is_empty() && Sha256::digest(end_entity.as_ref()).as_slice() == self.fingerprint {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                "the helper's certificate is not the paired one".into(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 is not used".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        // That the other side holds the certificate's key, not only a copy of the certificate.
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// The crypto everything here uses: ring, whatever the process default is.
pub fn provider() -> Arc<CryptoProvider> {
    // Deprecated by rustls only to steer towards aws-lc-rs and its post-quantum key exchange;
    // ring is the provider whose licence was approved (2026-12-17), and its key exchanges
    // (X25519, P-256, P-384) are what TLS 1.3 offers here.
    #[allow(
        deprecated,
        reason = "ring is the approved provider; the deprecation only steers to aws-lc-rs"
    )]
    Arc::new(rustls::crypto::ring::default_provider())
}

fn config(fingerprint: [u8; 32]) -> Result<ClientConfig, String> {
    let provider = provider();
    let verifier = Pinned {
        fingerprint,
        algorithms: provider.signature_verification_algorithms,
    };
    Ok(ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth())
}

pub(crate) type Stream = BufReader<StreamOwned<ClientConnection, TcpStream>>;

/// A connection to a remote helper, made at the first request and kept for the next ones.
pub(crate) struct RemoteSession {
    pairing: Pairing,
    low_priority: bool,
    timeout: Duration,
    max_answer: u64,
    stream: Option<Stream>,
    trouble: Option<Trouble>,
}

impl std::fmt::Debug for RemoteSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteSession")
            .field("pairing", &self.pairing)
            .field("connected", &self.stream.is_some())
            .finish()
    }
}

#[derive(Deserialize)]
struct Paired {
    #[allow(dead_code, reason = "its presence is the answer; the helper's version is not used")]
    paired: String,
}

#[derive(Deserialize)]
struct Refused {
    error: String,
}

impl RemoteSession {
    pub(crate) fn new(pairing: Pairing, low_priority: bool, timeout: Duration, max_answer: u64) -> RemoteSession {
        RemoteSession {
            pairing,
            low_priority,
            timeout,
            max_answer,
            stream: None,
            trouble: None,
        }
    }

    pub(crate) fn is_running(&self) -> bool {
        self.stream.is_some()
    }

    /// Closes the connection: the helper's process for it ends, and gives its memory back.
    pub(crate) fn end(&mut self) {
        self.stream = None;
    }

    /// Why the last request failed, when it was the connection's fault.
    pub(crate) fn trouble(&self) -> Option<Trouble> {
        self.trouble
    }

    /// Connects when there is no connection.
    pub(crate) fn start(&mut self) -> Result<(), String> {
        if self.stream.is_none() {
            self.trouble = None;
            match self.connect() {
                Ok(stream) => self.stream = Some(stream),
                Err((trouble, why)) => {
                    self.trouble = Some(trouble);
                    return Err(format!("the search helper at {}: {why}", self.pairing.address));
                }
            }
        }
        Ok(())
    }

    /// What closes the connection from another thread.
    pub(crate) fn stopper(&self) -> Option<crate::helper::Stopper> {
        let tcp = self.stream.as_ref()?.get_ref().sock.try_clone().ok()?;
        Some(crate::helper::Stopper::Connection(tcp))
    }

    /// Sends `request` and returns the answer line, connecting first when there is no connection.
    /// A failed connection is closed: the next request makes a new one, a helper process of its own
    /// there, which the caller loads first (`SearchSession::ask`).
    pub(crate) fn ask(&mut self, request: &[u8]) -> Result<Vec<u8>, String> {
        self.trouble = None;
        match self.exchange(request) {
            Ok(line) => crate::helper::refusal("fotela-search", line),
            Err((trouble, why)) => {
                self.stream = None;
                self.trouble = Some(trouble);
                Err(format!("the search helper at {}: {why}", self.pairing.address))
            }
        }
    }

    /// The next answer line to the request last sent (a download's progress, then its answer).
    pub(crate) fn next_answer(&mut self) -> Result<Vec<u8>, String> {
        let stream = self.stream.as_mut().ok_or("the search helper is not connected")?;
        match read_line(stream, self.max_answer) {
            Ok(line) => crate::helper::refusal("fotela-search", line),
            Err(why) => {
                self.stream = None;
                self.trouble = Some(Trouble::Unreachable);
                Err(format!("the search helper at {}: {why}", self.pairing.address))
            }
        }
    }

    fn exchange(&mut self, request: &[u8]) -> Result<Vec<u8>, (Trouble, String)> {
        if self.stream.is_none() {
            self.stream = Some(self.connect()?);
        }
        let stream = self.stream.as_mut().expect("connected above");
        let lost = |e: std::io::Error| (Trouble::Unreachable, format!("the connection was lost: {e}"));
        let tls = stream.get_mut();
        tls.write_all(request).and_then(|()| tls.flush()).map_err(lost)?;
        read_line(stream, self.max_answer).map_err(|why| (Trouble::Unreachable, why))
    }

    fn connect(&self) -> Result<Stream, (Trouble, String)> {
        let unreachable = |why: String| (Trouble::Unreachable, why);
        let mut stream = encrypted(&self.pairing, CERTIFICATE_NAME)?;
        let mut first = serde_json::to_vec(&serde_json::json!({
            "token": self.pairing.token,
            "low_priority": self.low_priority,
        }))
        .expect("serialises");
        first.push(b'\n');
        let tls = stream.get_mut();
        tls.write_all(&first)
            .and_then(|()| tls.flush())
            .map_err(|e| unreachable(format!("the connection was lost: {e}")))?;
        let answer = read_line(&mut stream, 4096).map_err(unreachable)?;
        if serde_json::from_slice::<Paired>(&answer).is_err() {
            // A shared helper with no place for one more connection of this household: tried again,
            // as one that cannot be reached is; the pairing is right.
            if serde_json::from_slice::<Refused>(&answer).is_ok_and(|r| r.error.starts_with("busy")) {
                return Err(unreachable("has no place for another connection now".into()));
            }
            return Err((Trouble::NotPaired, "refused the pairing: pair it again".into()));
        }
        let tcp = &stream.get_ref().sock;
        tcp.set_read_timeout(Some(self.timeout))
            .and_then(|()| tcp.set_write_timeout(Some(self.timeout)))
            .map_err(|e| unreachable(e.to_string()))?;
        Ok(stream)
    }
}

/// An encrypted connection to the paired program at `pairing`'s address, with nothing said on it
/// yet, not even the token. `name` is the one its certificate is made for. Reading and writing wait
/// at most [`CONNECT`].
pub(crate) fn encrypted(pairing: &Pairing, name: &'static str) -> Result<Stream, (Trouble, String)> {
    let unreachable = |why: String| (Trouble::Unreachable, why);
    let addresses: Vec<_> = pairing
        .address
        .to_socket_addrs()
        .map_err(|e| unreachable(format!("cannot be found: {e}")))?
        .collect();
    let mut tcp = Err(unreachable("has no address".into()));
    for address in addresses {
        match TcpStream::connect_timeout(&address, CONNECT) {
            Ok(stream) => {
                tcp = Ok(stream);
                break;
            }
            Err(e) => tcp = Err(unreachable(format!("cannot be reached: {e}"))),
        }
    }
    let tcp = tcp?;
    let deadline = |t| tcp.set_read_timeout(Some(t)).and_then(|()| tcp.set_write_timeout(Some(t)));
    deadline(CONNECT).map_err(|e| unreachable(e.to_string()))?;
    let _ = tcp.set_nodelay(true);
    let config = config(pairing.fingerprint).map_err(unreachable)?;
    let name = ServerName::try_from(name).expect("a DNS name");
    let mut tls = ClientConnection::new(Arc::new(config), name).map_err(|e| unreachable(e.to_string()))?;
    let mut tcp_ref = &tcp;
    while tls.is_handshaking() {
        if let Err(e) = tls.complete_io(&mut tcp_ref) {
            let paired = e
                .get_ref()
                .and_then(|inner| inner.downcast_ref::<rustls::Error>())
                .is_some_and(|r| matches!(r, rustls::Error::General(_) | rustls::Error::InvalidCertificate(_)));
            return Err(if paired {
                (
                    Trouble::NotPaired,
                    format!("is not the paired helper: its certificate is another, or not signed with its key ({e})"),
                )
            } else {
                unreachable(format!("the secure connection failed: {e}"))
            });
        }
    }
    Ok(BufReader::new(StreamOwned::new(tls, tcp)))
}

/// One line, its newline included, of at most `max` bytes.
pub(crate) fn read_line(stream: &mut impl BufRead, max: u64) -> Result<Vec<u8>, String> {
    let mut line = Vec::new();
    match stream.take(max).read_until(b'\n', &mut line) {
        Ok(_) if line.last() == Some(&b'\n') => Ok(line),
        Ok(0) => Err("the connection was closed".into()),
        Ok(_) => Err("an answer was cut short or too long".into()),
        Err(e) => Err(format!("the connection was lost: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn a_pairing_code_holds_a_token_and_a_fingerprint_and_nothing_else() {
        let c = code(TOKEN, b"a certificate");
        let pairing = Pairing::new("helper.lan:8471", &c).unwrap();
        let (address, token, fingerprint) = pairing.parts();
        assert_eq!((address, token), ("helper.lan:8471", TOKEN));
        assert_eq!(Pairing::from_parts(address, token, &fingerprint).unwrap(), pairing);
        assert!(!format!("{pairing:?}").contains(TOKEN), "Debug never shows the token");
        for bad in [
            "",
            "fs1",
            &c[..c.len() - 2],
            &c.replace("fs1", "fs2"),
            &format!("{c}.x"),
            &c.to_uppercase(),
        ] {
            assert!(Pairing::new("h:1", bad).is_err(), "{bad}");
        }
        for bad in ["", "helper", "a b:1"] {
            assert!(Pairing::new(bad, &c).is_err(), "{bad}");
        }
    }
}

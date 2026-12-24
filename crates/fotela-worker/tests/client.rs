//! A client of the worker that sends what it is told, for the tests of the front (`src/front/tests.rs`)
//! and of the whole program.

use fotela_job::{Credential, FromWorker, Hello, Job, Made, PROTOCOL, ToWorker, Want, Welcome};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

#[allow(
    deprecated,
    reason = "ring is the approved provider; the deprecation only steers to aws-lc-rs"
)]
fn ring() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Accepts any certificate: who the worker is, is `serve`'s to check.
#[derive(Debug)]
struct Any;

impl ServerCertVerifier for Any {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        ring().signature_verification_algorithms.supported_schemes()
    }
}

pub struct Client(pub BufReader<StreamOwned<ClientConnection, TcpStream>>);

impl Client {
    /// Encrypted, with nothing said yet.
    pub fn open(address: &str) -> Client {
        let provider = Arc::new(ring());
        let config = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Any))
            .with_no_client_auth();
        let tcp = TcpStream::connect(address).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let tls = ClientConnection::new(Arc::new(config), ServerName::try_from("fotela-worker").unwrap()).unwrap();
        Client(BufReader::new(StreamOwned::new(tls, tcp)))
    }

    /// The worker's answer to `token`.
    pub fn hello(address: &str, token: &str) -> (Client, FromWorker) {
        let mut client = Client::open(address);
        client.say(&ToWorker::Hello(Hello {
            protocol: PROTOCOL,
            credential: Credential::Token { token: token.into() },
        }));
        let answer = client.hear().expect("an answer").0;
        (client, answer)
    }

    pub fn welcome(address: &str, token: &str) -> (Client, Welcome) {
        match Client::hello(address, token) {
            (client, FromWorker::Welcome(welcome)) => (client, welcome),
            (_, other) => panic!("{other:?}"),
        }
    }

    pub fn say(&mut self, message: &ToWorker) {
        let line = serde_json::to_string(message).unwrap() + "\n";
        self.send(line.as_bytes());
    }

    /// The other side may have closed the connection: what it said is read afterwards.
    pub fn send(&mut self, bytes: &[u8]) {
        let tls = self.0.get_mut();
        let _ = tls.write_all(bytes).and_then(|()| tls.flush());
    }

    /// The next message and its bytes; none when the connection ended.
    pub fn hear(&mut self) -> Option<(FromWorker, Vec<u8>)> {
        let mut line = String::new();
        if !self.0.read_line(&mut line).is_ok_and(|n| n > 0) {
            return None;
        }
        let said: FromWorker = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
        let mut body = Vec::new();
        if let FromWorker::Made { bytes, .. } = &said {
            body.resize(*bytes as usize, 0);
            self.0.read_exact(&mut body).unwrap();
        }
        Some((said, body))
    }

    /// Every message to the end of the job, or of the connection.
    pub fn ask(&mut self, job: &Job, original: &[u8]) -> Vec<(FromWorker, Vec<u8>)> {
        self.say(&ToWorker::Job(job.clone()));
        self.send(original);
        let mut said = Vec::new();
        while let Some(message) = self.hear() {
            let last = matches!(message.0, FromWorker::Done { .. } | FromWorker::Error { .. });
            said.push(message);
            if last {
                break;
            }
        }
        said
    }
}

pub fn job(mime: &str, original: &[u8], want: Want) -> Job {
    Job {
        mime: mime.into(),
        orientation: None,
        size: None,
        bytes: original.len() as u64,
        hash: blake3::hash(original).to_hex().to_string(),
        want,
    }
}

/// The results among `said`.
pub fn made(said: &[(FromWorker, Vec<u8>)]) -> Vec<(&Made, &[u8])> {
    said.iter()
        .filter_map(|(m, body)| match m {
            FromWorker::Made { result, .. } => Some((result, body.as_slice())),
            _ => None,
        })
        .collect()
}

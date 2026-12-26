//! The download of a pack (design 3b): each file from its fixed address over
//! HTTPS, checked against its size and SHA-256 as it is written into the
//! staging folder ([`pack::install`]), the pack placed only once every file
//! matched. The certificates are checked against the system's own store; the
//! hash, not the host, decides what is installed.
//!
//! Only an administrator's request downloads: nothing here runs otherwise.

use crate::pack::{self, Known, KnownFile};
use std::io::Read;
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

/// Where the files come from: an HTTPS client and the certificates it trusts.
pub struct Source {
    agent: ureq::Agent,
}

impl Source {
    /// The system's own certificate store (the macOS keychain, Windows', the Linux CA bundle).
    pub fn system() -> Result<Source, String> {
        let found = rustls_native_certs::load_native_certs();
        if found.certs.is_empty() {
            let why = found.errors.first().map(|e| format!(": {e}")).unwrap_or_default();
            return Err(format!(
                "this computer has no certificates to check the download's address with{why}; install its CA certificates (ca-certificates on Linux), or install the model from its files"
            ));
        }
        let roots = found
            .certs
            .into_iter()
            .map(|c| Certificate::from_der(c.as_ref()).to_owned())
            .collect();
        Ok(Source::trusting(roots, STALL))
    }

    /// A source trusting only `roots`, giving a transfer up after `stall` without a byte.
    fn trusting(roots: Vec<Certificate<'static>>, stall: Duration) -> Source {
        #[allow(
            deprecated,
            reason = "ring is the approved provider; the deprecation only steers to aws-lc-rs"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::Specific(Arc::new(roots)))
            .unversioned_rustls_crypto_provider(provider)
            .build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(true)
            .max_redirects(REDIRECTS)
            .timeout_connect(Some(CONNECT))
            .timeout_per_read(Some(stall))
            .timeout_recv_response(Some(stall))
            .user_agent(concat!("fotela-search/", env!("CARGO_PKG_VERSION")))
            .build();
        Source {
            agent: config.new_agent(),
        }
    }

    /// The body of `url`, which must be `file.size` bytes long when it says how long it is.
    fn open(&self, url: &str, file: &KnownFile) -> Result<impl Read + use<>, String> {
        let response = self
            .agent
            .get(url)
            .call()
            .map_err(|e| format!("cannot download {}: {}", file.name, said(&e)))?;
        let body = response.into_body();
        if let Some(length) = body.content_length()
            && length != file.size
        {
            return Err(format!(
                "{} is not the published file: the server sends {length} bytes, not {}",
                file.name, file.size
            ));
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

/// Downloads `known` into `<models>/<id>/` from each file's own address. `progress` is told
/// the bytes written so far and the pack's size; an `Err` from it stops the download.
pub fn download(
    models: &Path,
    known: &'static Known,
    source: &Source,
    progress: &mut dyn FnMut(u64, u64) -> Result<(), String>,
) -> Result<(), String> {
    download_from(models, known, source, &|file| file.url.to_owned(), progress)
}

/// [`download`], each file from `address(file)`.
fn download_from(
    models: &Path,
    known: &'static Known,
    source: &Source,
    address: &dyn Fn(&KnownFile) -> String,
    progress: &mut dyn FnMut(u64, u64) -> Result<(), String>,
) -> Result<(), String> {
    let total = known.size();
    let mut before = 0u64;
    progress(0, total)?;
    pack::install(models, known, |file, into| {
        let body = source.open(&address(file), file)?;
        let counted = Counted {
            inner: body,
            done: before,
            total,
            progress: &mut *progress,
            stopped: None,
        };
        let mut counted = counted;
        let copied = pack::copy_checked(&mut counted, into, file);
        if let Some(why) = counted.stopped.take() {
            return Err(why);
        }
        copied?;
        before += file.size;
        Ok(())
    })
}

/// A body that tells `progress` how far the pack has come as it is read.
struct Counted<'a, R> {
    inner: R,
    done: u64,
    total: u64,
    progress: &'a mut dyn FnMut(u64, u64) -> Result<(), String>,
    /// Why `progress` stopped it, when it did.
    stopped: Option<String>,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buffer)?;
        self.done += n as u64;
        if let Err(why) = (self.progress)(self.done, self.total) {
            self.stopped = Some(why);
            return Err(std::io::Error::other("stopped"));
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::{Eg2Params, KNOWN};
    use sha2::{Digest, Sha256};
    use std::io::{BufRead, BufReader, Write};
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
        #[allow(deprecated, reason = "the provider the helper uses")]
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
        fn source(&self) -> Source {
            Source::trusting(
                vec![Certificate::from_der(&self.certificate).to_owned()],
                Duration::from_secs(1),
            )
        }
        fn address(&self) -> impl Fn(&KnownFile) -> String + use<> {
            let port = self.port;
            move |file| format!("https://localhost:{port}/{}", file.name)
        }
    }

    fn sha(bytes: &[u8]) -> &'static str {
        let hex: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
        Box::leak(hex.into_boxed_str())
    }

    /// A pack of two small files, `a.bin` and `b.bin`, with these contents.
    fn small(a: &[u8], b: &[u8]) -> &'static Known {
        let files: &'static [KnownFile] = Box::leak(Box::new([
            KnownFile {
                name: "a.bin",
                sha256: sha(a),
                size: a.len() as u64,
                url: "",
            },
            KnownFile {
                name: "b.bin",
                sha256: sha(b),
                size: b.len() as u64,
                url: "",
            },
        ]));
        Box::leak(Box::new(Known {
            id: "small",
            name: "Small",
            family: "eg2",
            dim: 4,
            licence: "MIT",
            files,
            eg2: None::<Eg2Params>,
            replaced_by: None,
        }))
    }

    const A: &[u8] = b"the first file of the pack";
    const B: &[u8] = b"and the second, a little longer than the first";

    fn fetched(models: &Path, known: &'static Known, server: &Server) -> (Result<(), String>, Vec<(u64, u64)>) {
        let mut seen = Vec::new();
        let done = download_from(models, known, &server.source(), &server.address(), &mut |done, total| {
            seen.push((done, total));
            Ok(())
        });
        (done, seen)
    }

    #[test]
    fn a_pack_is_downloaded_whole_checked_and_placed_with_its_progress_told() {
        let known = small(A, B);
        let server = server(vec![("/a.bin", ok(A)), ("/b.bin", ok(B))]);
        let models = tempfile::tempdir().unwrap();
        let (done, seen) = fetched(models.path(), known, &server);
        done.unwrap();
        assert!(known.installed(models.path()));
        assert_eq!(std::fs::read(models.path().join("small/a.bin")).unwrap(), A);
        assert_eq!(std::fs::read(models.path().join("small/b.bin")).unwrap(), B);
        let total = (A.len() + B.len()) as u64;
        assert_eq!(seen.first(), Some(&(0, total)));
        assert_eq!(seen.last(), Some(&(total, total)));
        assert!(seen.windows(2).all(|w| w[0].0 <= w[1].0), "{seen:?}");
        assert_eq!(*server.asked.lock().unwrap(), ["/a.bin", "/b.bin"]);
    }

    #[test]
    fn a_file_that_is_not_the_published_one_installs_nothing_and_keeps_what_was_installed() {
        let known = small(A, B);
        let models = tempfile::tempdir().unwrap();
        let first = server(vec![("/a.bin", ok(A)), ("/b.bin", ok(B))]);
        fetched(models.path(), known, &first).0.unwrap();
        let mut changed = B.to_vec();
        changed[3] ^= 1;
        let tampered = server(vec![("/a.bin", ok(A)), ("/b.bin", ok(&changed))]);
        let why = fetched(models.path(), known, &tampered).0.unwrap_err();
        assert!(why.contains("b.bin is not the published file"), "{why}");
        assert_eq!(std::fs::read(models.path().join("small/b.bin")).unwrap(), B);
        assert!(!models.path().join(".install-small").exists());
    }

    #[test]
    fn a_file_of_another_length_is_refused_before_it_is_read() {
        let known = small(A, B);
        let server = server(vec![("/a.bin", ok(B))]);
        let models = tempfile::tempdir().unwrap();
        let why = fetched(models.path(), known, &server).0.unwrap_err();
        assert!(why.contains(&format!("sends {} bytes, not {}", B.len(), A.len())), "{why}");
        assert!(!known.installed(models.path()));
    }

    #[test]
    fn a_file_cut_short_is_refused() {
        let known = small(A, B);
        let short = Reply {
            length: None,
            ..ok(&A[..10])
        };
        let server = server(vec![("/a.bin", short)]);
        let models = tempfile::tempdir().unwrap();
        let why = fetched(models.path(), known, &server).0.unwrap_err();
        assert!(why.contains("a.bin is not the published file: 10 bytes"), "{why}");
        assert!(!known.installed(models.path()));
    }

    #[test]
    fn a_redirect_is_followed_to_https_and_refused_to_http() {
        let known = small(A, B);
        let models = tempfile::tempdir().unwrap();
        let sent = |to: String| Reply {
            code: 302,
            headers: vec![("location".into(), to)],
            ..ok(b"")
        };
        // Each file is sent on to another path, as GitHub sends a release file to its download host.
        let redirecting = server_with(|port| {
            vec![
                ("/a.bin", sent(format!("https://localhost:{port}/store/a"))),
                ("/b.bin", sent(format!("https://localhost:{port}/store/b"))),
                ("/store/a", ok(A)),
                ("/store/b", ok(B)),
            ]
        });
        fetched(models.path(), known, &redirecting).0.unwrap();
        assert_eq!(
            *redirecting.asked.lock().unwrap(),
            ["/a.bin", "/store/a", "/b.bin", "/store/b"]
        );

        let plain = server(vec![("/a.bin", sent("http://localhost:1/a".into()))]);
        let elsewhere = tempfile::tempdir().unwrap();
        let why = fetched(elsewhere.path(), known, &plain).0.unwrap_err();
        assert!(why.contains("an address that is not https"), "{why}");
    }

    #[test]
    fn a_transfer_that_stops_sending_is_given_up() {
        let known = small(A, B);
        let stuck = Reply { stall: true, ..ok(A) };
        let server = server(vec![("/a.bin", stuck)]);
        let models = tempfile::tempdir().unwrap();
        let started = std::time::Instant::now();
        let why = fetched(models.path(), known, &server).0.unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
        assert!(why.contains("a.bin"), "{why}");
        assert!(!known.installed(models.path()));
    }

    #[test]
    fn a_download_stopped_by_its_progress_installs_nothing() {
        let known = small(A, B);
        let server = server(vec![("/a.bin", ok(A)), ("/b.bin", ok(B))]);
        let models = tempfile::tempdir().unwrap();
        let why = download_from(models.path(), known, &server.source(), &server.address(), &mut |done, _| {
            if done > 0 { Err("cancelled".into()) } else { Ok(()) }
        })
        .unwrap_err();
        assert_eq!(why, "cancelled");
        assert!(!known.installed(models.path()));
        assert!(!models.path().join(".install-small").exists());
    }

    #[test]
    fn a_server_whose_certificate_is_not_trusted_is_refused() {
        let known = small(A, B);
        let server = server(vec![("/a.bin", ok(A))]);
        let other = self::server(vec![]);
        let models = tempfile::tempdir().unwrap();
        let why = download_from(models.path(), known, &other.source(), &server.address(), &mut |_, _| Ok(())).unwrap_err();
        assert!(why.contains("cannot download a.bin"), "{why}");
        assert!(server.asked.lock().unwrap().is_empty());
    }

    /// The one test that connects anywhere: the pinned Apache licence text, through the
    /// system's certificate store and the real network, only with `FOTELA_TEST_DOWNLOAD=works`.
    #[test]
    fn a_file_is_downloaded_through_the_systems_certificates() {
        const APACHE: &str = "https://www.apache.org/licenses/LICENSE-2.0.txt";
        let promised = std::env::var("FOTELA_TEST_DOWNLOAD").is_ok_and(|v| v == "works");
        if !promised {
            eprintln!("download: NOT TESTED through the network (FOTELA_TEST_DOWNLOAD is not works)");
            return;
        }
        let files: &'static [KnownFile] = Box::leak(Box::new([KnownFile {
            name: "LICENSE-2.0.txt",
            sha256: "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
            size: 11358,
            url: APACHE,
        }]));
        let known: &'static Known = Box::leak(Box::new(Known {
            id: "apache",
            name: "Apache",
            family: "eg2",
            dim: 4,
            licence: "Apache-2.0",
            files,
            eg2: None,
            replaced_by: None,
        }));
        let models = tempfile::tempdir().unwrap();
        download(models.path(), known, &Source::system().unwrap(), &mut |_, _| Ok(())).unwrap();
        assert!(known.installed(models.path()));
    }

    #[test]
    fn every_file_of_every_known_pack_has_an_https_address_of_the_release() {
        for known in KNOWN {
            for file in known.files {
                assert!(
                    file.url
                        .starts_with("https://github.com/fotela-app/fotela/releases/download/")
                        && file.url.ends_with(file.name),
                    "{}",
                    file.url
                );
            }
        }
    }
}

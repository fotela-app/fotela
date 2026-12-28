//! `fotela-search serve --listen` as fotela reaches it: the real program on
//! this computer's loopback, asked through fotela's own client
//! (`fotela_media::remote`). The same vectors as a local helper's need the
//! real pack (`FOTELA_SEARCH_MODELS`); without it that test says NOT TESTED.

use fotela_media::remote::{Pairing, Trouble};
use fotela_media::search::SearchHelper;
use std::io::{BufRead, BufReader, Read};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_fotela-search");

/// A listening helper, ended when dropped.
struct Front {
    child: Child,
    address: String,
    code: String,
    models: tempfile::TempDir,
}

impl Drop for Front {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Front {
    fn start() -> Front {
        Front::with(tempfile::tempdir().unwrap())
    }

    /// With its packs and identity in `models`.
    fn with(models: tempfile::TempDir) -> Front {
        let mut child = Command::new(PROGRAM)
            .args(["serve", "--listen", "127.0.0.1:0", "--models"])
            .arg(models.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let address = lines.next().unwrap().unwrap();
        let code = lines.next().unwrap().unwrap();
        // Read on, so that the pipe never fills.
        std::thread::spawn(move || for _ in lines {});
        Front {
            child,
            address: address.strip_prefix("fotela-search: listening on ").unwrap().to_owned(),
            code: code.strip_prefix("pairing code: ").unwrap().to_owned(),
            models,
        }
    }

    fn helper(&self) -> SearchHelper {
        self.helper_with(&self.code)
    }

    fn helper_with(&self, code: &str) -> SearchHelper {
        SearchHelper::remote(Pairing::new(&self.address, code).unwrap(), Path::new("/unused"))
    }
}

#[test]
fn a_paired_fotela_is_answered_as_by_a_local_helper() {
    let front = Front::start();
    let packs = front.helper().packs().unwrap();
    assert_eq!((packs[0].id.as_str(), packs[0].installed), ("eg2q8", false));
    // A refusal of the request, not of the connection.
    let failure = front.helper().works("eg2").unwrap_err();
    assert_eq!(failure.trouble, None, "{failure}");
    assert!(failure.message.contains("not installed"), "{failure}");
    assert!(!front.helper().remove("eg2").unwrap());
    assert!(front.models.path().join("remote/token").is_file());
    let install = front.helper().install(&[]).unwrap_err();
    assert!(install.contains("install the pack there"), "{install}");
}

#[test]
fn another_token_or_another_certificate_is_not_the_paired_helper() {
    let front = Front::start();
    let other = Front::start();
    let parts: Vec<&str> = front.code.split('.').collect();
    let wrong_token = format!("fs1.{}.{}", "0".repeat(32), parts[2]);
    let failure = front.helper_with(&wrong_token).packs().unwrap_err();
    assert_eq!(failure.trouble, Some(Trouble::NotPaired), "{failure}");
    // The address of another helper, with this one's code: its certificate is another.
    let failure = SearchHelper::remote(Pairing::new(&other.address, &front.code).unwrap(), Path::new("/unused"))
        .packs()
        .unwrap_err();
    assert_eq!(failure.trouble, Some(Trouble::NotPaired), "{failure}");
    assert!(failure.message.contains("certificate"), "{failure}");
    assert!(!failure.message.contains(parts[1]), "never the token: {failure}");
}

#[test]
fn a_new_token_unpairs_a_running_helper_at_once() {
    let front = Front::start();
    front.helper().packs().unwrap();
    let reset = std::process::Command::new(PROGRAM)
        .args(["pair", "--reset", "--models"])
        .arg(front.models.path())
        .output()
        .unwrap();
    assert!(reset.status.success(), "{}", String::from_utf8_lossy(&reset.stderr));
    let code = String::from_utf8(reset.stdout).unwrap();
    let code = code.trim().strip_prefix("pairing code: ").unwrap();
    assert_ne!(code, front.code);
    let failure = front.helper().packs().unwrap_err();
    assert_eq!(failure.trouble, Some(Trouble::NotPaired), "{failure}");
    front.helper_with(code).packs().unwrap();
}

#[test]
fn a_copy_of_the_certificate_without_its_key_is_not_the_paired_helper() {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use std::sync::Arc;
    let front = Front::start();
    let certificate = std::fs::read(front.models.path().join("remote/certificate.der")).unwrap();
    // The paired helper's certificate, presented with another key.
    let impostor = rcgen::KeyPair::generate().unwrap();
    #[allow(deprecated, reason = "ring is the approved provider")]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let key = provider
        .key_provider
        .load_private_key(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(impostor.serialize_der())))
        .unwrap();
    let certified = Arc::new(rustls::sign::CertifiedKey::new(vec![CertificateDer::from(certificate)], key));
    #[derive(Debug)]
    struct Always(Arc<rustls::sign::CertifiedKey>);
    impl rustls::server::ResolvesServerCert for Always {
        fn resolve(&self, _: rustls::server::ClientHello<'_>) -> Option<Arc<rustls::sign::CertifiedKey>> {
            Some(self.0.clone())
        }
    }
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Always(certified)));
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let took_token = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let took = took_token.clone();
    std::thread::spawn(move || {
        for tcp in listener.incoming() {
            let Ok(tcp) = tcp else { return };
            let tls = rustls::ServerConnection::new(config.clone()).unwrap();
            let mut stream = rustls::StreamOwned::new(tls, tcp);
            let mut byte = [0u8; 1];
            if stream.read(&mut byte).is_ok_and(|n| n > 0) {
                took.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
    });
    let failure = SearchHelper::remote(Pairing::new(&address, &front.code).unwrap(), Path::new("/unused"))
        .packs()
        .unwrap_err();
    assert_eq!(failure.trouble, Some(Trouble::NotPaired), "{failure}");
    assert!(
        failure.message.contains("BadSignature"),
        "the handshake's signature is checked: {failure}"
    );
    assert!(
        !took_token.load(std::sync::atomic::Ordering::SeqCst),
        "the token was never sent to it"
    );
}

#[test]
fn a_helper_that_cannot_be_reached_is_said_to_be_unreachable() {
    let front = Front::start();
    let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let failure = SearchHelper::remote(Pairing::new(&gone, &front.code).unwrap(), Path::new("/unused"))
        .packs()
        .unwrap_err();
    assert_eq!(failure.trouble, Some(Trouble::Unreachable), "{failure}");
}

#[test]
fn at_most_four_connections_are_served_and_a_silent_one_is_closed_after_ten_seconds() {
    let front = Front::start();
    let silent: Vec<TcpStream> = (0..4).map(|_| TcpStream::connect(&front.address).unwrap()).collect();
    std::thread::sleep(Duration::from_millis(300));
    let failure = front.helper().packs().unwrap_err();
    assert_eq!(failure.trouble, Some(Trouble::Unreachable), "a fifth: {failure}");
    // Silent: closed within the deadline, which frees their places.
    let began = Instant::now();
    for mut s in silent {
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut rest = Vec::new();
        let _ = s.read_to_end(&mut rest);
    }
    let took = began.elapsed();
    assert!(took < Duration::from_secs(15), "closed after {took:?}");
    // A place is free a moment after its connection is closed.
    let until = Instant::now() + Duration::from_secs(5);
    while let Err(failure) = front.helper().packs() {
        assert!(Instant::now() < until, "no place was freed: {failure}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A photo and a text give the same vectors from a helper on this computer and from the same
/// helper listening, with the real pack.
#[cfg(unix)]
#[test]
fn the_real_pack_gives_the_same_vectors_local_and_remote() {
    let promised = std::env::var("FOTELA_TEST_SEARCH").is_ok_and(|v| v == "works");
    let Some(installed) = std::env::var_os("FOTELA_SEARCH_MODELS") else {
        assert!(
            !promised,
            "FOTELA_TEST_SEARCH says the helper works, but FOTELA_SEARCH_MODELS is not set"
        );
        eprintln!("fotela-search: NOT TESTED (FOTELA_SEARCH_MODELS is not set)");
        return;
    };
    let installed = Path::new(&installed);
    let local = SearchHelper::stand_in(Path::new(PROGRAM), &[], installed);
    let packs: Vec<_> = (local.packs().unwrap().into_iter()).filter(|p| p.installed).collect();
    if packs.is_empty() {
        assert!(
            !promised,
            "FOTELA_TEST_SEARCH says the helper works, but no pack is installed"
        );
        eprintln!("fotela-search: NOT TESTED (no pack is installed)");
    }
    for pack in packs {
        let local = local.works(&pack.id).unwrap();
        // The pack's own folder, not a copy; the remote's identity in a folder of its own.
        let models = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(installed.join(&pack.id), models.path().join(&pack.id)).unwrap();
        let front = Front::with(models);
        let remote = front.helper().works(&pack.id).unwrap();
        assert_eq!(remote.identity(), local.identity());
        for known in &fotela_media::search::KNOWN {
            let picture = image::load_from_memory(known.jpeg).unwrap().into_rgb8();
            let vectors = [&remote, &local].map(|e| (e.photo(&picture).unwrap(), e.text(known.text).unwrap()));
            assert_eq!(vectors[0], vectors[1], "{} with {}", known.file, pack.id);
        }
    }
}

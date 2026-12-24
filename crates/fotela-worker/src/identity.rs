//! The worker's own key and certificate, made at the first start in the data folder. A household's
//! pairing code has its token and the certificate's SHA-256, by which fotela knows the worker.
//!
//! `fotela-search` has the same for its own front, on purpose not shared: it depends on no other crate
//! of this project.

use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use sha2::{Digest, Sha256};
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::sync::Arc;

const CODE_PREFIX: &str = "fw1";

pub struct Identity {
    key: Vec<u8>,
    certificate: Vec<u8>,
}

impl Identity {
    /// The identity kept in `data`, made the first time.
    pub fn load_or_make(data: &Path) -> Result<Identity, String> {
        // The certificate is written last: with it, the key is there and whole. Only when it is not
        // there is another made, never because it cannot be read: every household knows this one.
        let read = |name: &str| std::fs::read(data.join(name));
        let unreadable = |name: &str, e: std::io::Error| {
            let file = data.join(name);
            format!(
                "{}: {e}: put it back from a copy; with another one every household pairs again",
                file.display()
            )
        };
        let kept = || match read("certificate.der") {
            Ok(certificate) => match read("key.der") {
                Ok(key) => Ok(Some(Identity { key, certificate })),
                Err(e) => Err(unreadable("key.der", e)),
            },
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(unreadable("certificate.der", e)),
        };
        if let Some(identity) = kept()? {
            return Ok(identity);
        }
        // One program at a time makes it (a worker that starts, a household added): a code with the
        // fingerprint of a certificate written over would never pair.
        let failed = |e: std::io::Error| format!("{}: {e}", data.display());
        std::fs::create_dir_all(data).map_err(failed)?;
        let lock = open_private(&data.join("identity.lock")).map_err(failed)?;
        lock.lock().map_err(failed)?;
        if let Some(identity) = kept()? {
            return Ok(identity);
        }
        if !crate::households::labels(data)?.is_empty() {
            return Err(unreadable("certificate.der", ErrorKind::NotFound.into()));
        }
        let key = rcgen::KeyPair::generate().map_err(|e| format!("no key could be made: {e}"))?;
        let certificate = rcgen::CertificateParams::new(vec!["fotela-worker".to_owned()])
            .and_then(|params| params.self_signed(&key))
            .map_err(|e| format!("no certificate could be made: {e}"))?;
        let identity = Identity {
            key: key.serialize_der(),
            certificate: certificate.der().to_vec(),
        };
        write_private(&data.join("key.der"), &identity.key)?;
        write_private(&data.join("certificate.der"), &identity.certificate)?;
        Ok(identity)
    }

    /// What an administrator gives fotela for the household with `token`.
    pub fn code_for(&self, token: &str) -> String {
        let fingerprint: String = Sha256::digest(&self.certificate).iter().map(|b| format!("{b:02x}")).collect();
        format!("{CODE_PREFIX}.{token}.{fingerprint}")
    }

    pub fn config(&self) -> Result<ServerConfig, String> {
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

/// 128 random bits.
pub fn new_token() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random bytes: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Opens `path` to be written from its start, made for its owner only.
pub fn open_private(path: &Path) -> std::io::Result<std::fs::File> {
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
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let staged = path.with_extension("new");
    let written = open_private(&staged)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .and_then(|()| std::fs::rename(&staged, path));
    written.map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_that_make_the_identity_at_the_same_moment_have_the_same_one() {
        for _ in 0..5 {
            let dir = tempfile::tempdir().unwrap();
            let codes: Vec<String> = std::thread::scope(|s| {
                let made: Vec<_> = (0..8)
                    .map(|_| s.spawn(|| Identity::load_or_make(dir.path()).unwrap().code_for("t")))
                    .collect();
                made.into_iter().map(|t| t.join().unwrap()).collect()
            });
            let kept = Identity::load_or_make(dir.path()).unwrap().code_for("t");
            assert!(codes.iter().all(|c| *c == kept), "a code that is not the worker's");
        }
    }
    #[test]
    fn an_identity_that_cannot_be_read_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let code = || Identity::load_or_make(dir.path()).map(|i| i.code_for("t"));
        let first = code().unwrap();
        crate::households::add(dir.path(), "one").unwrap();
        for name in ["key.der", "certificate.der"] {
            let (file, aside) = (dir.path().join(name), dir.path().join("aside"));
            std::fs::rename(&file, &aside).unwrap();
            assert!(code().unwrap_err().contains(name));
            // There, but not to be read.
            std::fs::create_dir(&file).unwrap();
            assert!(code().unwrap_err().contains(name));
            std::fs::remove_dir(&file).unwrap();
            std::fs::rename(&aside, &file).unwrap();
            assert_eq!(code().unwrap(), first);
        }
        // Killed between the two files, before there was a household.
        crate::households::remove(dir.path(), "one").unwrap();
        std::fs::remove_file(dir.path().join("certificate.der")).unwrap();
        assert_ne!(code().unwrap(), first);
    }
}

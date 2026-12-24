//! A photo worker that runs in the test's own process, honest unless it is told otherwise.

use crate::faces::PhotoFaces;
use crate::remote::provider;
use crate::{Stored, THUMB_VERSION, thumbnail};
use fotela_job::{Can, Code, Credential, FromWorker, Job, MAX_ORIGINAL, Made, PROTOCOL, Pack, ToWorker, Welcome, What};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// The token it takes.
pub const TOKEN: &str = "0123456789abcdef0123456789abcdef";
/// The versions it offers.
pub const FACES: &str = "sface-0000000a";
pub const IDENTITY: &str = "stand-0000000a";
pub const DIM: u32 = 8;

/// What it says in answer to a job.
pub enum Said {
    Made(Made, Vec<u8>),
    Message(FromWorker),
    /// The connection is closed there and then.
    HangUp,
}

type Answers = Arc<dyn Fn(&Job, &[u8]) -> Vec<Said> + Send + Sync>;

struct Shared {
    can: Mutex<Can>,
    answers: Mutex<Answers>,
    jobs: Mutex<Vec<Job>>,
    /// Said in place of a welcome.
    turned_away: Mutex<Option<FromWorker>>,
    places: AtomicUsize,
    taken: AtomicUsize,
    connections: AtomicUsize,
    /// Connections are closed as they are made, and open ones at their next job.
    down: AtomicBool,
}

pub struct StandIn {
    pub address: String,
    /// Of its certificate, in hexadecimal.
    pub fingerprint: String,
    shared: Arc<Shared>,
}

/// Everything, as [`honest`] makes it.
pub fn can() -> Can {
    Can {
        types: ["image/jpeg", "image/png"].map(str::to_owned).to_vec(),
        max_bytes: MAX_ORIGINAL,
        thumbnails: THUMB_VERSION,
        pixels: crate::search::PIXELS,
        faces: vec![FACES.into()],
        search: vec![Pack {
            id: "stand".into(),
            dim: DIM,
            identity: IDENTITY.into(),
            previous: Vec::new(),
        }],
    }
}

/// A vector of unit length that says which photo it is of.
pub fn vector_of(hash: &str) -> Vec<f32> {
    vector_as_long(hash, DIM as usize)
}

/// The same with `dim` numbers.
pub fn vector_as_long(hash: &str, dim: usize) -> Vec<f32> {
    let raw: Vec<f32> = hash.bytes().cycle().take(dim).map(|b| f32::from(b) - 40.0).collect();
    let length = raw.iter().map(|v| v * v).sum::<f32>().sqrt();
    raw.iter().map(|v| v / length).collect()
}

/// The thumbnails as fotela makes them, no faces, and [`vector_of`] the photo; under a model of
/// fotela's own, [`vector_as_long`] as that one's.
pub fn honest(job: &Job, original: &[u8]) -> Vec<Said> {
    let stored = Stored {
        orientation: job.orientation,
        size: job.size.map(|[w, h]| (w, h)),
        duration_ms: None,
    };
    let mut said = Vec::new();
    if let Some(wanted) = &job.want.thumbnails {
        for &edge in &wanted.edges {
            let what = What::Thumbnail { edge };
            said.push(match thumbnail(Cursor::new(original), &job.mime, stored, edge) {
                Ok(t) => Said::Made(
                    Made::Thumbnail {
                        edge,
                        version: wanted.version,
                        provisional: t.provisional,
                    },
                    t.jpeg,
                ),
                Err(_) => Said::Message(FromWorker::NotMade {
                    what,
                    code: Code::Undecodable,
                }),
            });
        }
    }
    if let Some(v) = &job.want.vector {
        let dim = if v.identity == IDENTITY { DIM as usize } else { 512 };
        let bytes = vector_as_long(&job.hash, dim).iter().flat_map(|n| n.to_le_bytes()).collect();
        let made = Made::Vector {
            identity: v.identity.clone(),
            pixels: v.pixels,
        };
        said.push(Said::Made(made, bytes));
    }
    if let Some(version) = &job.want.faces {
        let entry = PhotoFaces {
            orientation: job.orientation.and_then(|o| u8::try_from(o).ok()).unwrap_or(0),
            faces: Vec::new(),
        };
        let made = Made::Faces {
            version: version.clone(),
        };
        said.push(Said::Made(made, entry.encode()));
    }
    said
}

impl StandIn {
    pub fn start() -> StandIn {
        let key = rcgen::KeyPair::generate().unwrap();
        let certificate = rcgen::CertificateParams::new(vec!["fotela-worker".to_owned()])
            .unwrap()
            .self_signed(&key)
            .unwrap();
        let fingerprint = Sha256::digest(certificate.der()).iter().map(|b| format!("{b:02x}")).collect();
        let key = rustls::pki_types::PrivateKeyDer::try_from(key.serialize_der()).unwrap();
        let config = ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate.der().clone()], key)
            .unwrap();
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let shared = Arc::new(Shared {
            can: Mutex::new(can()),
            answers: Mutex::new(Arc::new(honest)),
            jobs: Mutex::new(Vec::new()),
            turned_away: Mutex::new(None),
            places: AtomicUsize::new(usize::MAX),
            taken: AtomicUsize::new(0),
            connections: AtomicUsize::new(0),
            down: AtomicBool::new(false),
        });
        let front = Arc::clone(&shared);
        std::thread::spawn(move || {
            for tcp in listener.incoming().flatten() {
                if front.down.load(Ordering::SeqCst) {
                    continue;
                }
                front.connections.fetch_add(1, Ordering::SeqCst);
                let (config, front) = (Arc::clone(&config), Arc::clone(&front));
                std::thread::spawn(move || front.serve(config, tcp));
            }
        });
        StandIn {
            address,
            fingerprint,
            shared,
        }
    }

    pub fn offers(&self, can: Can) {
        *self.shared.can.lock().unwrap() = can;
    }

    pub fn answers(&self, with: impl Fn(&Job, &[u8]) -> Vec<Said> + Send + Sync + 'static) {
        *self.shared.answers.lock().unwrap() = Arc::new(with);
    }

    /// Whoever connects is told this in place of a welcome.
    pub fn turns_away(&self, with: Option<FromWorker>) {
        *self.shared.turned_away.lock().unwrap() = with;
    }

    /// Takes this many connections at once, and tells one more to ask again in a minute.
    pub fn has_places(&self, places: usize) {
        self.shared.places.store(places, Ordering::SeqCst);
    }

    pub fn set_down(&self, down: bool) {
        self.shared.down.store(down, Ordering::SeqCst);
    }

    /// The jobs it was given, in their order.
    pub fn jobs(&self) -> Vec<Job> {
        self.shared.jobs.lock().unwrap().clone()
    }

    pub fn connections(&self) -> usize {
        self.shared.connections.load(Ordering::SeqCst)
    }
}

impl Shared {
    fn serve(&self, config: Arc<ServerConfig>, tcp: TcpStream) {
        let mut stream = BufReader::new(StreamOwned::new(ServerConnection::new(config).unwrap(), tcp));
        let say = |stream: &mut BufReader<StreamOwned<ServerConnection, TcpStream>>, message: &FromWorker, body: &[u8]| {
            let mut line = serde_json::to_vec(message).unwrap();
            line.push(b'\n');
            let tls = stream.get_mut();
            (tls.write_all(&line)
                .and_then(|()| tls.write_all(body))
                .and_then(|()| tls.flush()))
            .is_ok()
        };
        let mut line = String::new();
        let mut hears = |stream: &mut BufReader<StreamOwned<ServerConnection, TcpStream>>| -> Option<ToWorker> {
            line.clear();
            stream.read_line(&mut line).ok().filter(|n| *n > 0)?;
            serde_json::from_str(&line).ok()
        };
        let Some(ToWorker::Hello(hello)) = hears(&mut stream) else {
            return;
        };
        if let Some(away) = self.turned_away.lock().unwrap().clone() {
            say(&mut stream, &away, &[]);
            return;
        }
        let Credential::Token { token } = hello.credential;
        if token != TOKEN {
            let refused = FromWorker::Error {
                code: Code::Refused,
                seconds: None,
            };
            say(&mut stream, &refused, &[]);
            return;
        }
        struct Place<'a>(&'a AtomicUsize);
        impl Drop for Place<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let before = self.taken.fetch_add(1, Ordering::SeqCst);
        let _place = Place(&self.taken);
        if before >= self.places.load(Ordering::SeqCst) {
            let busy = FromWorker::Error {
                code: Code::Busy,
                seconds: Some(60),
            };
            say(&mut stream, &busy, &[]);
            return;
        }
        let welcome = FromWorker::Welcome(Welcome {
            protocol: PROTOCOL,
            worker: "stand-in".into(),
            can: self.can.lock().unwrap().clone(),
        });
        if !say(&mut stream, &welcome, &[]) {
            return;
        }
        while let Some(ToWorker::Job(job)) = hears(&mut stream) {
            let mut original = vec![0; job.bytes as usize];
            if stream.read_exact(&mut original).is_err() || self.down.load(Ordering::SeqCst) {
                return;
            }
            self.jobs.lock().unwrap().push(job.clone());
            let answers = Arc::clone(&self.answers.lock().unwrap());
            let mut ended = false;
            for said in answers(&job, &original) {
                let sent = match said {
                    Said::Made(result, body) => {
                        let bytes = body.len() as u64;
                        say(&mut stream, &FromWorker::Made { result, bytes }, &body)
                    }
                    Said::Message(message) => {
                        ended |= matches!(message, FromWorker::Done { .. });
                        let last = matches!(message, FromWorker::Error { .. } | FromWorker::Done { leave: true });
                        say(&mut stream, &message, &[]) && !last
                    }
                    Said::HangUp => false,
                };
                if !sent {
                    return;
                }
            }
            if !ended && !say(&mut stream, &FromWorker::Done { leave: false }, &[]) {
                return;
            }
        }
    }
}

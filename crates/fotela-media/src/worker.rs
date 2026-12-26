//! A photo worker on another computer, as `serve` speaks to it (OpenSpec
//! `derived-workers`; `docs/reference/worker-protocol.md`): one connection,
//! one photo at a time.
//!
//! The worker is known by its pairing, as a remote search helper is
//! ([`crate::remote`]). What it answers is not trusted: a result that was not
//! asked for ends the connection, and one that is not what it says it is
//! ([`Answer::Wrong`]) is never handed over.

use crate::faces::{self, PhotoFaces};
use crate::remote::{CONNECT, Pairing, Stream, Trouble, encrypted, read_line};
use crate::search::is_vector;
use crate::{Stored, shown_aspect};
use fotela_job::{Can, Code, Credential, FromWorker, Hello, Job, MAX_LINE, MAX_RESULT, Made, PROTOCOL, ToWorker, What};
use std::io::{Cursor, Read, Write};
use std::time::Duration;

/// The name a worker's certificate is made for; it is not what is checked.
const CERTIFICATE_NAME: &str = "fotela-worker";
/// How long the worker may take between two messages. It gives a job up itself after 10 minutes.
const ANSWERS_WITHIN: Duration = Duration::from_secs(630);
/// How long a piece of the original may wait to be sent.
const TAKES_WITHIN: Duration = Duration::from_secs(60);

/// Why a connection could not be made, or ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// The worker could not be reached, or the connection was lost.
    Unreachable(String),
    /// It is not the paired worker (another certificate), or it refused the token.
    NotPaired(String),
    /// Every place is taken: how long to wait before asking again.
    Busy(Duration),
    /// The two speak no common version, or it said something it should not.
    Unusable(String),
    /// It ended the job with this code.
    Said(Code),
    /// The original could not be read here.
    Original(String),
}

impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ended::Unreachable(why) | Ended::NotPaired(why) | Ended::Unusable(why) => f.write_str(why),
            Ended::Busy(_) => f.write_str("every place is taken"),
            Ended::Said(code) => write!(f, "it answered {}", code.as_str()),
            Ended::Original(why) => write!(f, "the original cannot be read: {why}"),
        }
    }
}

/// What came of one thing a job wanted.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// A JPEG within the edge asked for and of the photo's proportions. One that is `provisional`
    /// is not to be kept.
    Thumbnail { edge: u32, jpeg: Vec<u8>, provisional: bool },
    /// The faces, under the version asked for.
    Faces(PhotoFaces),
    /// The search vector, under the identity asked for.
    Vector(Vec<f32>),
    /// There is none.
    Not(What, Code),
    /// It is not what it should be, and was dropped.
    Wrong(What),
}

/// A connection to a worker that took the token.
pub struct Worker {
    stream: Stream,
    can: Can,
    version: String,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Worker").field("version", &self.version).finish()
    }
}

impl Worker {
    pub fn connect(pairing: &Pairing) -> Result<Worker, Ended> {
        let mut stream = encrypted(pairing, CERTIFICATE_NAME).map_err(|(trouble, why)| match trouble {
            Trouble::NotPaired => Ended::NotPaired(why),
            Trouble::Unreachable | Trouble::Cut => Ended::Unreachable(why),
        })?;
        let hello = ToWorker::Hello(Hello {
            protocol: PROTOCOL,
            credential: Credential::Token {
                token: pairing.parts().1.to_owned(),
            },
        });
        // What it answered says more than that it closed the connection.
        let sent = say(&mut stream, &hello);
        let welcome = match hear(&mut stream) {
            Ok(FromWorker::Welcome(welcome)) => welcome,
            Ok(FromWorker::Error {
                code: Code::Busy,
                seconds,
            }) => {
                return Err(Ended::Busy(Duration::from_secs(seconds.unwrap_or(10).into())));
            }
            Ok(FromWorker::Error { code: Code::Refused, .. }) => {
                return Err(Ended::NotPaired("it refused the token: pair it again".into()));
            }
            Ok(FromWorker::Error {
                code: Code::Protocol, ..
            }) => {
                return Err(Ended::Unusable(
                    "it is of another version: upgrade the older of the two".into(),
                ));
            }
            Ok(FromWorker::Error { code, .. }) => return Err(Ended::Said(code)),
            Ok(_) => return Err(Ended::Unusable("it did not answer as a photo worker does".into())),
            Err(why) => return Err(sent.err().unwrap_or(why)),
        };
        if welcome.protocol != PROTOCOL || !welcome.can.is_sound() {
            return Err(Ended::Unusable("it did not answer as a photo worker does".into()));
        }
        let tcp = &stream.get_ref().sock;
        tcp.set_read_timeout(Some(ANSWERS_WITHIN))
            .and_then(|()| tcp.set_write_timeout(Some(TAKES_WITHIN)))
            .map_err(|e| Ended::Unreachable(e.to_string()))?;
        Ok(Worker {
            stream,
            can: welcome.can,
            version: welcome.worker.chars().filter(|c| !c.is_control()).take(40).collect(),
        })
    }

    /// What it can do.
    pub fn can(&self) -> &Can {
        &self.can
    }

    /// Its own version, for people.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Has `job` made from `original`, and hands over what came of each thing it wants, once each.
    /// Says whether another photo may be sent on this connection. After an error none may, and
    /// what was not handed over was not made.
    pub fn make(&mut self, job: &Job, original: &mut dyn Read, done: &mut dyn FnMut(Answer)) -> Result<bool, Ended> {
        let sent = say(&mut self.stream, &ToWorker::Job(job.clone())).and_then(|()| self.send(job.bytes, original));
        if let Err(why @ Ended::Original(_)) = sent {
            return Err(why);
        }
        if sent.is_err() {
            // It may have said why it takes no more: that is there already, or never comes.
            let _ = self.stream.get_ref().sock.set_read_timeout(Some(CONNECT));
        }
        let mut left = job.want.each();
        loop {
            let said = match (hear(&mut self.stream), &sent) {
                (Ok(said), _) => said,
                (Err(_), Err(why)) => return Err(why.clone()),
                (Err(why), Ok(())) => return Err(why),
            };
            match said {
                FromWorker::Made { result, bytes } => {
                    let what = result.what();
                    if !job.want.includes(&result) || !take(&mut left, what) || bytes > MAX_RESULT {
                        return Err(Ended::Unusable("it sent a result nobody asked for".into()));
                    }
                    let mut body = vec![0; bytes as usize];
                    self.stream.read_exact(&mut body).map_err(lost)?;
                    done(self.checked(job, result, body).unwrap_or(Answer::Wrong(what)));
                }
                FromWorker::NotMade { what, code } => {
                    if !take(&mut left, what) {
                        return Err(Ended::Unusable("it spoke of a result nobody asked for".into()));
                    }
                    done(Answer::Not(what, code));
                }
                FromWorker::Done { leave } => {
                    // Whatever it left out was not made.
                    left.drain(..).for_each(|what| done(Answer::Not(what, Code::Failed)));
                    return match sent {
                        Ok(()) => Ok(!leave),
                        Err(why) => Err(why),
                    };
                }
                FromWorker::Error {
                    code: Code::Busy,
                    seconds,
                } => return Err(Ended::Busy(Duration::from_secs(seconds.unwrap_or(10).into()))),
                FromWorker::Error { code, .. } => return Err(Ended::Said(code)),
                FromWorker::Welcome(_) => {
                    return Err(Ended::Unusable("it did not answer as a photo worker does".into()));
                }
            }
        }
    }

    /// Exactly `bytes` of the original. One that is shorter or longer now is not the photo the job
    /// speaks of.
    fn send(&mut self, bytes: u64, original: &mut dyn Read) -> Result<(), Ended> {
        let unreadable = |e: std::io::Error| Ended::Original(e.to_string());
        let changed = || Ended::Original("its length changed".into());
        let tls = self.stream.get_mut();
        let mut piece = vec![0; 64 << 10];
        let mut left = bytes;
        while left > 0 {
            let most = piece.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            let n = match original.read(&mut piece[..most]) {
                Ok(0) => return Err(changed()),
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(unreadable(e)),
            };
            tls.write_all(&piece[..n]).map_err(lost)?;
            left -= n as u64;
        }
        tls.flush().map_err(lost)?;
        match original.read(&mut piece[..1]) {
            Ok(0) => Ok(()),
            Ok(_) => Err(changed()),
            Err(e) => Err(unreadable(e)),
        }
    }

    /// What `body` is, when it is what `result` says.
    fn checked(&self, job: &Job, result: Made, body: Vec<u8>) -> Option<Answer> {
        match result {
            Made::Thumbnail { edge, provisional, .. } => is_thumbnail(&body, job, edge).then_some(Answer::Thumbnail {
                edge,
                jpeg: body,
                provisional,
            }),
            Made::Faces { version } => {
                let entry = PhotoFaces::decode(&body)?;
                let model = faces::model_of_version(&version)?;
                let turned = job.orientation.and_then(|o| u8::try_from(o).ok()).unwrap_or(0);
                (entry.orientation == turned && faces::describes(&entry, model)).then_some(Answer::Faces(entry))
            }
            Made::Vector { identity, .. } => {
                let has = |p: &&fotela_job::Pack| p.identity == identity || p.previous.contains(&identity);
                let dim = self.can.search.iter().find(has)?.dim as usize;
                let (numbers, rest) = body.as_chunks::<4>();
                let vector: Vec<f32> = numbers.iter().map(|n| f32::from_le_bytes(*n)).collect();
                (rest.is_empty() && is_vector(&vector, dim)).then_some(Answer::Vector(vector))
            }
        }
    }
}

/// Takes `what` off the list, and says whether it was on it.
fn take(left: &mut Vec<What>, what: What) -> bool {
    let at = left.iter().position(|w| *w == what);
    at.map(|at| left.remove(at)).is_some()
}

fn lost(e: std::io::Error) -> Ended {
    Ended::Unreachable(format!("the connection was lost: {e}"))
}

fn say(stream: &mut Stream, message: &ToWorker) -> Result<(), Ended> {
    let mut line = serde_json::to_vec(message).expect("a message serialises");
    line.push(b'\n');
    let tls = stream.get_mut();
    tls.write_all(&line).and_then(|()| tls.flush()).map_err(lost)
}

fn hear(stream: &mut Stream) -> Result<FromWorker, Ended> {
    let line = read_line(stream, MAX_LINE as u64).map_err(Ended::Unreachable)?;
    // Not with the parser's words, which quote what was sent.
    serde_json::from_slice(&line).map_err(|_| Ended::Unusable("it did not answer as a photo worker does".into()))
}

/// Whether `jpeg` is whole and decodes, is within `edge` and has the proportions of the photo. Its size is read
/// before it is decoded, so that a small file cannot become a picture that fills the memory.
fn is_thumbnail(jpeg: &[u8], job: &Job, edge: u32) -> bool {
    let read = || image::ImageReader::with_format(Cursor::new(jpeg), image::ImageFormat::Jpeg);
    let Ok((width, height)) = read().into_dimensions() else {
        return false;
    };
    // The decoder takes one that was cut short, and fills in the rest: its end is looked for.
    if width == 0 || height == 0 || width.max(height) > edge || !jpeg.ends_with(&[0xff, 0xd9]) {
        return false;
    }
    let stored = Stored {
        orientation: job.orientation,
        size: job.size.map(|[w, h]| (w, h)),
        duration_ms: None,
    };
    let known = shown_aspect(&job.mime, stored.size, stored.orientation, None);
    known.is_none_or(|aspect| has_aspect(width, height, aspect, &job.mime)) && read().decode().is_ok()
}

/// Whether `width` x `height` is a picture of proportions `aspect` made smaller: each side is
/// rounded to whole pixels, at least one. A DNG is developed to its default crop, a little smaller
/// than the size recorded, and a HEIC is turned as its own structure says, not as EXIF does.
fn has_aspect(width: u32, height: u32, aspect: f64, mime: &str) -> bool {
    let (w, h) = (f64::from(width), f64::from(height));
    let near = |aspect: f64| {
        let off = (w - h * aspect).abs().min((h - w / aspect).abs());
        off <= 1.5 || (matches!(mime, "image/heic" | "image/x-adobe-dng") && (w / h / aspect - 1.0).abs() < 0.1)
    };
    near(aspect) || (mime == "image/heic" && near(1.0 / aspect))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::faces::Found;
    use crate::testkit::JpegSpec;
    use crate::testkit::worker::{FACES, IDENTITY, Said, StandIn, TOKEN, can, honest, vector_of};
    use fotela_job::{Thumbnails, Vector, Want};
    use fotela_protocol::journal::FaceBox;

    fn pairing(worker: &StandIn) -> Pairing {
        Pairing::from_parts(&worker.address, TOKEN, &worker.fingerprint).unwrap()
    }

    /// Any 64 digits that differ from photo to photo do here.
    fn hash_of(original: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(original).iter().map(|b| format!("{b:02x}")).collect()
    }

    /// A job for a 400 x 300 photo turned by orientation 6, with everything wanted.
    fn job(original: &[u8]) -> Job {
        Job {
            mime: "image/jpeg".into(),
            orientation: Some(6),
            size: Some([400, 300]),
            bytes: original.len() as u64,
            hash: hash_of(original),
            want: Want {
                thumbnails: Some(Thumbnails {
                    version: crate::THUMB_VERSION,
                    edges: vec![256, 1440],
                }),
                faces: Some(FACES.into()),
                vector: Some(Vector {
                    identity: IDENTITY.into(),
                    pixels: crate::search::PIXELS,
                }),
            },
        }
    }

    fn picture(width: u32, height: u32) -> Vec<u8> {
        crate::testkit::photo_jpeg(&JpegSpec::default(), width, height)
    }

    fn original() -> Vec<u8> {
        picture(400, 300)
    }

    /// What comes of the whole job, and how it ended.
    fn made(worker: &StandIn) -> (Vec<Answer>, Result<bool, Ended>) {
        let original = original();
        let mut answers = Vec::new();
        let mut connected = Worker::connect(&pairing(worker)).unwrap();
        let ended = connected.make(&job(&original), &mut original.as_slice(), &mut |a| answers.push(a));
        (answers, ended)
    }

    #[test]
    fn a_photo_is_sent_once_and_comes_back_with_everything_that_was_wanted() {
        let worker = StandIn::start();
        let (answers, ended) = made(&worker);
        assert_eq!(ended, Ok(true));
        assert_eq!(worker.jobs(), [job(&original())]);
        let stored = Stored {
            orientation: Some(6),
            size: Some((400, 300)),
            duration_ms: None,
        };
        let thumb = |edge| Answer::Thumbnail {
            edge,
            jpeg: crate::thumbnail(Cursor::new(original()), "image/jpeg", stored, edge)
                .unwrap()
                .jpeg,
            provisional: false,
        };
        let hash = job(&original()).hash;
        let faces = PhotoFaces {
            orientation: 6,
            faces: Vec::new(),
        };
        let all = [
            thumb(256),
            thumb(1440),
            Answer::Vector(vector_of(&hash)),
            Answer::Faces(faces),
        ];
        assert_eq!(answers, all);
    }

    #[test]
    fn only_the_paired_worker_is_told_the_token_and_each_refusal_says_what_is_wrong() {
        let worker = StandIn::start();
        let other = Pairing::from_parts(&worker.address, TOKEN, &"ab".repeat(32)).unwrap();
        assert!(matches!(Worker::connect(&other), Err(Ended::NotPaired(_))));
        let token = Pairing::from_parts(&worker.address, &"0".repeat(32), &worker.fingerprint).unwrap();
        assert!(matches!(Worker::connect(&token), Err(Ended::NotPaired(_))));
        let error = |code, seconds| Some(FromWorker::Error { code, seconds });
        worker.turns_away(error(Code::Busy, Some(7)));
        assert_eq!(
            Worker::connect(&pairing(&worker)).unwrap_err(),
            Ended::Busy(Duration::from_secs(7))
        );
        worker.turns_away(error(Code::Protocol, None));
        assert!(matches!(Worker::connect(&pairing(&worker)), Err(Ended::Unusable(_))));
        worker.turns_away(None);
        worker.set_down(true);
        assert!(matches!(Worker::connect(&pairing(&worker)), Err(Ended::Unreachable(_))));
        worker.set_down(false);
        let many = vec!["image/jpeg".to_owned(); fotela_job::MAX_LISTED + 1];
        worker.offers(Can { types: many, ..can() });
        assert!(matches!(Worker::connect(&pairing(&worker)), Err(Ended::Unusable(_))));
    }

    /// Every result as an honest worker makes it, but for those `change` makes otherwise.
    fn changed(change: impl Fn(&Made, Vec<u8>) -> Vec<u8> + Send + Sync + 'static) -> Vec<Answer> {
        let worker = StandIn::start();
        worker.answers(move |job, original| {
            (honest(job, original).into_iter())
                .map(|said| match said {
                    Said::Made(made, body) => {
                        let body = change(&made, body);
                        Said::Made(made, body)
                    }
                    other => other,
                })
                .collect()
        });
        let (answers, ended) = made(&worker);
        assert_eq!(ended, Ok(true), "the rest of the job is of use");
        assert_eq!(answers.len(), 4);
        answers.into_iter().filter(|a| matches!(a, Answer::Wrong(_))).collect()
    }

    #[test]
    fn a_result_that_is_not_what_it_says_is_dropped_and_the_others_are_handed_over() {
        let thumbs = [256, 1440].map(|edge| Answer::Wrong(What::Thumbnail { edge }));
        let of_thumbs = |body: fn() -> Vec<u8>| {
            changed(
                move |made, was| {
                    if matches!(made, Made::Thumbnail { .. }) { body() } else { was }
                },
            )
        };
        assert_eq!(of_thumbs(|| b"not a picture".to_vec()), thumbs);
        assert_eq!(of_thumbs(|| picture(1441, 1922)), thumbs, "larger than the edge");
        assert_eq!(of_thumbs(|| picture(200, 150)), thumbs, "not turned");
        assert_eq!(of_thumbs(|| picture(150, 150)), thumbs, "another photo's proportions");
        let cut = || {
            let mut jpeg = picture(150, 200);
            jpeg.truncate(jpeg.len() / 3);
            jpeg
        };
        assert_eq!(of_thumbs(cut), thumbs, "cut short");

        let of_vector = |body: fn(Vec<u8>) -> Vec<u8>| {
            changed(
                move |made, was| {
                    if matches!(made, Made::Vector { .. }) { body(was) } else { was }
                },
            )
        };
        let no_vector = [Answer::Wrong(What::Vector)];
        assert_eq!(of_vector(|v| v[4..].to_vec()), no_vector, "too short");
        assert_eq!(of_vector(|v| [v, vec![0]].concat()), no_vector, "not whole numbers");
        assert_eq!(of_vector(|v| vec![0; v.len()]), no_vector, "not of unit length");
        assert_eq!(of_vector(|v| f32::NAN.to_le_bytes().repeat(v.len() / 4)), no_vector);

        let of_faces = |entry: PhotoFaces| {
            changed(move |made, was| {
                if matches!(made, Made::Faces { .. }) {
                    entry.encode()
                } else {
                    was
                }
            })
        };
        let face = |score, vector: Vec<f32>| Found {
            face_box: FaceBox::new(1000, 1000, 500, 500).unwrap(),
            landmarks: [[0; 2]; 5],
            score,
            short_side_px: 40,
            vector,
        };
        let entry = move |orientation, score, vector| PhotoFaces {
            orientation,
            faces: vec![face(score, vector)],
        };
        let unit = || vec![(1.0f32 / 128.0).sqrt(); 128];
        let no_faces = [Answer::Wrong(What::Faces)];
        let sound = of_faces(entry(6, 0.9, unit()));
        assert_eq!(sound, [], "one that is as it should be passes");
        assert_eq!(of_faces(entry(1, 0.9, unit())), no_faces, "turned otherwise");
        assert_eq!(of_faces(entry(6, 1.5, unit())), no_faces, "its score");
        assert_eq!(of_faces(entry(6, 0.9, vec![1.0])), no_faces, "another model's");
        assert_eq!(of_faces(entry(6, 0.9, vec![1.0; 128])), no_faces, "not of unit length");
    }

    #[test]
    fn a_result_nobody_asked_for_ends_the_connection() {
        let thumb = |edge, version| {
            let made = Made::Thumbnail {
                edge,
                version,
                provisional: false,
            };
            Said::Made(made, picture(150, 200))
        };
        let version = crate::THUMB_VERSION;
        // The last is the same one twice.
        let answers = [
            vec![(512, version)],
            vec![(256, version + 1)],
            vec![(256, version), (256, version)],
        ];
        for (n, sent) in answers.into_iter().enumerate() {
            let worker = StandIn::start();
            worker.answers(move |_, _| sent.iter().map(|&(e, v)| thumb(e, v)).collect());
            let (answers, ended) = made(&worker);
            assert!(matches!(ended, Err(Ended::Unusable(_))), "{n}: {ended:?}");
            assert_eq!(answers.len(), n / 2, "{n}");
        }
    }

    #[test]
    fn what_a_worker_leaves_out_or_says_it_cannot_make_is_told_of_each_thing() {
        let worker = StandIn::start();
        worker.answers(|_, _| {
            vec![Said::Message(FromWorker::NotMade {
                what: What::Vector,
                code: Code::Unsupported,
            })]
        });
        let (answers, ended) = made(&worker);
        assert_eq!(ended, Ok(true));
        let not = |what| Answer::Not(what, Code::Failed);
        let thumb = |edge| not(What::Thumbnail { edge });
        assert_eq!(
            answers,
            [
                Answer::Not(What::Vector, Code::Unsupported),
                thumb(256),
                thumb(1440),
                not(What::Faces)
            ]
        );
    }

    #[test]
    fn a_job_that_ends_early_says_how_and_the_next_photo_needs_another_connection() {
        let worker = StandIn::start();
        let last = |message: FromWorker| move |_: &Job, _: &[u8]| vec![Said::Message(message.clone())];
        worker.answers(last(FromWorker::Error {
            code: Code::WrongHash,
            seconds: None,
        }));
        assert_eq!(made(&worker).1, Err(Ended::Said(Code::WrongHash)));
        worker.answers(last(FromWorker::Done { leave: true }));
        assert_eq!(made(&worker).1, Ok(false), "another household waits");
        worker.answers(|_, _| vec![Said::HangUp]);
        assert!(matches!(made(&worker).1, Err(Ended::Unreachable(_))));
    }

    #[test]
    fn an_original_that_is_not_as_long_as_the_job_says_is_the_originals_fault() {
        let worker = StandIn::start();
        let original = original();
        for (bytes, is) in [(original.len() + 1, "shorter"), (original.len() - 1, "longer")] {
            let mut connected = Worker::connect(&pairing(&worker)).unwrap();
            let job = Job {
                bytes: bytes as u64,
                ..job(&original)
            };
            let ended = connected.make(&job, &mut original.as_slice(), &mut |a| panic!("{a:?}"));
            assert!(matches!(ended, Err(Ended::Original(_))), "{is}: {ended:?}");
        }
    }
}

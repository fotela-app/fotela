//! The process of one household: makes what a job wants from the photo in its scratch folder. It
//! speaks the contract over its pipes, and says of a failure only a code.

use crate::session::{ORIGINAL, read_line};
use fotela_job::{Can, Code, FromWorker, Job, MAX_LINE, MAX_ORIGINAL, Made, Pack, ToWorker, What};
use fotela_media::faces::{self, FaceEngine, FaceModel, NotLooked, PhotoFaces};
use fotela_media::photo::{self, NotDescribed, Wanted};
use fotela_media::search::{self, PIXELS, SearchEngine};
use fotela_media::{Stored, THUMB_VERSION, ThumbError, can_thumbnail};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};

/// The types a worker takes: photos. A video would be sent whole for one frame of it.
const TYPES: [&str; 6] = [
    "image/jpeg",
    "image/png",
    "image/gif",
    "image/webp",
    "image/heic",
    "image/x-adobe-dng",
];

/// What works on this computer: every decoder and model is tried.
pub fn can(models: Option<&Path>) -> Can {
    let faces = faces::face_engine().map_or(Vec::new(), |e| e.models().iter().map(|(_, v)| v.clone()).collect());
    Can {
        types: TYPES.iter().filter(|t| can_thumbnail(t)).map(|t| (*t).to_owned()).collect(),
        max_bytes: MAX_ORIGINAL,
        thumbnails: THUMB_VERSION,
        pixels: PIXELS,
        faces,
        search: models.map(packs).unwrap_or_default(),
    }
}

/// The installed search models that pass their check.
fn packs(models: &Path) -> Vec<Pack> {
    let Some(helper) = search::this_helper(models) else {
        return Vec::new();
    };
    let packs = helper.packs().unwrap_or_else(|why| {
        eprintln!("fotela-worker: no search vectors: {why}");
        Vec::new()
    });
    let mut found = Vec::new();
    for pack in packs.into_iter().filter(|p| p.installed) {
        match helper.works(&pack.id) {
            Ok(engine) => found.push(Pack {
                id: pack.id,
                dim: engine.dim() as u32,
                identity: pack.identity,
                previous: pack.previous,
            }),
            Err(why) => eprintln!("fotela-worker: no search vectors by {}: {why}", pack.id),
        }
    }
    found
}

/// Takes jobs on standard input until it is closed. `can` is what [`can`] found when the front
/// started: nothing is checked again.
pub fn serve(can: Can, models: Option<PathBuf>) -> Result<(), String> {
    let mut bench = Bench {
        faces: None,
        search: None,
        can,
        models,
    };
    let mut from = std::io::stdin().lock();
    while let Some(line) = read_line(&mut from, MAX_LINE) {
        let Ok(ToWorker::Job(job)) = serde_json::from_slice(&line) else {
            return Err("not a job".into());
        };
        bench.make(&job)?;
    }
    Ok(())
}

/// The models of one session, loaded when the first photo wants them.
struct Bench {
    faces: Option<FaceEngine>,
    /// The search model loaded, and the identity it was asked for under.
    search: Option<(String, SearchEngine)>,
    can: Can,
    models: Option<PathBuf>,
}

impl Bench {
    fn make(&mut self, job: &Job) -> Result<(), String> {
        let want = &job.want;
        let mut out = Out::default();
        // What this worker does not have is said first, and the rest is made.
        let thumbnails = want.thumbnails.as_ref();
        let edges: &[u32] = thumbnails.map_or(&[], |t| &t.edges);
        let edges = if thumbnails.is_none_or(|t| t.version == THUMB_VERSION) {
            edges
        } else {
            for &edge in edges {
                out.not(What::Thumbnail { edge }, Code::Unsupported);
            }
            &[]
        };
        let vector = want.vector.as_ref().and_then(|v| {
            let loaded = if v.pixels == PIXELS {
                self.search(&v.identity)
            } else {
                Err(Code::Unsupported)
            };
            loaded.map_err(|code| out.not(What::Vector, code)).ok()
        });
        let model = want.faces.as_ref().and_then(|version| {
            let model = self.face_model(version);
            if model.is_none() {
                out.not(What::Faces, Code::Unsupported);
            }
            model
        });
        let faces = self.faces.as_ref().zip(model);
        let wanted = Wanted {
            thumbnails: edges,
            vector: vector.and(self.search.as_ref()).map(|(_, engine)| engine),
            faces,
        };
        let stored = Stored {
            orientation: job.orientation,
            size: job.size.map(|[w, h]| (w, h)),
            duration_ms: None,
        };
        let original = std::fs::File::open(ORIGINAL).map_err(|e| e.to_string())?;
        photo::make(BufReader::new(original), &job.mime, stored, &wanted, &mut |made| match made {
            photo::Made::Thumbnail { edge, thumbnail } => match thumbnail {
                Ok(t) => {
                    let made = Made::Thumbnail {
                        edge,
                        version: THUMB_VERSION,
                        provisional: t.provisional,
                    };
                    out.made(made, &t.jpeg);
                }
                Err(e) => out.not(What::Thumbnail { edge }, picture(&e)),
            },
            photo::Made::Vector(vector) => match (vector, &want.vector) {
                (Ok(vector), Some(v)) => {
                    let made = Made::Vector {
                        identity: v.identity.clone(),
                        pixels: v.pixels,
                    };
                    out.made(made, &vector.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>());
                }
                (Err(NotDescribed::Picture(e)), _) => out.not(What::Vector, picture(&e)),
                _ => out.not(What::Vector, Code::Failed),
            },
            photo::Made::Faces(faces) => match (faces, &want.faces) {
                (Ok(faces), Some(version)) => {
                    let orientation = job.orientation.and_then(|o| u8::try_from(o).ok()).unwrap_or(0);
                    let entry = PhotoFaces { orientation, faces };
                    let version = version.clone();
                    out.made(Made::Faces { version }, &entry.encode());
                }
                (Err(NotLooked::Picture(e)), _) => out.not(What::Faces, picture(&e)),
                _ => out.not(What::Faces, Code::Failed),
            },
        });
        out.say(&FromWorker::Done { leave: false }, &[]);
        out.lost.map_or(Ok(()), Err)
    }

    /// Which model has `version`, with the engine there to be asked.
    fn face_model(&mut self, version: &str) -> Option<FaceModel> {
        let models: Vec<(FaceModel, String)> = (self.can.faces.iter())
            .filter_map(|v| {
                let of = |m: &FaceModel| v.strip_prefix(m.name()).is_some_and(|rest| rest.starts_with('-'));
                Some((FaceModel::ALL.into_iter().find(of)?, v.clone()))
            })
            .collect();
        let model = models.iter().find(|(_, v)| v == version).map(|(m, _)| *m)?;
        if self.faces.is_none() {
            self.faces = Some(faces::this_helper()?.checked_before(models));
        }
        Some(model)
    }

    /// Has the search model that makes vectors under `identity` loaded, in place of another one.
    fn search(&mut self, identity: &str) -> Result<(), Code> {
        if self.search.as_ref().is_some_and(|(loaded, _)| loaded == identity) {
            return Ok(());
        }
        let has = |p: &&Pack| p.identity == identity || p.previous.iter().any(|i| i == identity);
        let pack = self.can.search.iter().find(has).ok_or(Code::Unsupported)?;
        let helper = self
            .models
            .as_deref()
            .and_then(search::this_helper)
            .ok_or(Code::Unsupported)?;
        // Two at once would take the memory of both.
        self.search = None;
        let before = (pack.identity != identity).then_some(identity);
        let engine = helper.checked_before(&pack.id, before).map_err(|_| Code::Failed)?;
        if engine.identity() != identity {
            return Err(Code::Failed);
        }
        self.search = Some((identity.to_owned(), engine));
        Ok(())
    }
}

fn picture(e: &ThumbError) -> Code {
    match e {
        ThumbError::Unsupported(_) => Code::Unsupported,
        ThumbError::Decode(_) => Code::Undecodable,
    }
}

/// Standard output, and whether it was lost.
#[derive(Default)]
struct Out {
    lost: Option<String>,
}

impl Out {
    fn made(&mut self, result: Made, bytes: &[u8]) {
        let made = FromWorker::Made {
            result,
            bytes: bytes.len() as u64,
        };
        self.say(&made, bytes);
    }

    fn not(&mut self, what: What, code: Code) {
        self.say(&FromWorker::NotMade { what, code }, &[]);
    }

    fn say(&mut self, message: &FromWorker, body: &[u8]) {
        if self.lost.is_some() {
            return;
        }
        let mut out = std::io::stdout().lock();
        let said = serde_json::to_vec(message)
            .map_err(std::io::Error::other)
            .and_then(|mut line| {
                line.push(b'\n');
                out.write_all(&line)?;
                out.write_all(body)?;
                out.flush()
            });
        self.lost = said.err().map(|e| e.to_string());
    }
}

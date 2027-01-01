//! `fotela-faces`: finds the faces in a picture and describes each one as a
//! vector, for fotela.
//!
//! fotela runs this program as a separate process, so that the
//! neural-network runtime is never linked into fotela itself, and a crash or
//! a memory spike while a model runs cannot take fotela down.
//!
//! Contract (`README.md` has it in full):
//!
//! - `fotela-faces detect --models <dir> [--more-models <dir>]
//!   --model sface|edgeface [--min-score <0..1>]` reads one binary PPM (P6, 8-bit RGB) from stdin and
//!   writes one JSON object to stdout:
//!   `{"model": "<name>-<8 hex>", "faces": [{"box": [x, y, w, h],
//!   "landmarks": [[x, y] x 5], "score": s, "vector": [...]}]}`, in the
//!   picture's pixels, best score first, each vector of unit length.
//!   Exit 0 on success, 1 on failure (one line on stderr, nothing on stdout),
//!   2 on a usage error.
//! - `fotela-faces serve --models <dir> [--more-models <dir>]` answers requests on stdin until it
//!   ends: each is one line of JSON, `{"detect": "<model>", "bytes": n}` or
//!   `{"describe": "<model>", "landmarks": [[[x, y] x 5], ...], "bytes": n}`,
//!   followed by a PPM of exactly `n` bytes; each answer is one line of JSON,
//!   the object `detect` writes, `{"model": ..., "vectors": [...]}`, or
//!   `{"error": "..."}` for a request that failed. The models are read once
//!   and their plans kept, so a picture costs only its own work.
//! - `--more-models` names a second folder, where a model that is not in the
//!   first is looked for when it is asked for. The detector and SFace are
//!   taken from the first alone.
//! - `fotela-faces --version` prints the version.

mod align;
mod models;
mod ppm;
mod yunet;

use models::{Detector, Recogniser, Recognition};
use ppm::Picture;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Detections scoring below this are not faces. Lower than OpenCV's 0.9:
/// fotela drops weak faces itself, later, with more to go on.
const MIN_SCORE: f32 = 0.6;

/// The longest request line `serve` reads: landmarks for a few thousand faces.
const MAX_REQUEST_LINE: u64 = 1 << 20;

const USAGE: &str =
    "usage: fotela-faces detect --models <dir> [--more-models <dir>] --model sface|edgeface [--min-score <0..1>] < picture.ppm > faces.json
       fotela-faces serve --models <dir> [--more-models <dir>]";

#[derive(Debug, PartialEq)]
enum Command {
    Detect {
        models: Folders,
        model: Recogniser,
        min_score: f32,
    },
    Serve {
        models: Folders,
    },
}

/// Where the model files are.
#[derive(Debug, PartialEq)]
struct Folders {
    models: PathBuf,
    /// Where a model that is not in `models` may be.
    more: Option<PathBuf>,
}

impl Folders {
    /// The folder `which` is read from, looked for each time: a file may come later.
    fn of(&self, which: Recogniser) -> &Path {
        match &self.more {
            Some(more) if which != Recogniser::SFace && !self.models.join(which.file()).is_file() => more,
            _ => &self.models,
        }
    }
}

#[derive(Serialize)]
struct Answer {
    model: String,
    faces: Vec<Face>,
}

#[derive(Serialize)]
struct Face {
    #[serde(rename = "box")]
    bbox: [f32; 4],
    landmarks: [[f32; 2]; 5],
    score: f32,
    vector: Vec<f32>,
}

#[derive(Serialize)]
struct Described {
    model: String,
    vectors: Vec<Vec<f32>>,
}

/// One request to `serve`; exactly one of `detect` and `describe` names the model.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    detect: Option<String>,
    describe: Option<String>,
    min_score: Option<f32>,
    landmarks: Option<Vec<[[f32; 2]; 5]>>,
    bytes: usize,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["--version"] {
        println!("fotela-faces {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let Some(command) = parse_args(&args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let done = match command {
        Command::Detect {
            models,
            model,
            min_score,
        } => detect_once(Models::new(models), model, min_score),
        Command::Serve { models } => serve(Models::new(models)),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("fotela-faces: {message}");
            ExitCode::from(1)
        }
    }
}

fn parse_args(args: &[String]) -> Option<Command> {
    let (command, mut rest) = args.split_first()?;
    let (mut models, mut more, mut model, mut min_score) = (None, None, None, None);
    while let [flag, value, tail @ ..] = rest {
        match flag.as_str() {
            "--models" => models = Some(PathBuf::from(value)),
            "--more-models" => more = Some(PathBuf::from(value)),
            "--model" => model = Some(Recogniser::ALL.into_iter().find(|r| r.name() == value)?),
            "--min-score" => min_score = Some(value.parse().ok().filter(|s: &f32| *s > 0.0 && *s <= 1.0)?),
            _ => return None,
        }
        rest = tail;
    }
    if !rest.is_empty() {
        return None;
    }
    let models = Folders { models: models?, more };
    match command.as_str() {
        "detect" => Some(Command::Detect {
            models,
            model: model?,
            min_score: min_score.unwrap_or(MIN_SCORE),
        }),
        "serve" if model.is_none() && min_score.is_none() => Some(Command::Serve { models }),
        _ => None,
    }
}

/// The model files, each read the first time it is needed and
/// kept, with its plans, for as long as the program runs.
struct Models {
    folders: Folders,
    detector: Option<Detector>,
    recognisers: Vec<Recognition>,
}

impl Models {
    fn new(folders: Folders) -> Models {
        Models {
            folders,
            detector: None,
            recognisers: Vec::new(),
        }
    }

    /// The detector and `which`, read now if they were not yet. A missing
    /// file fails only a request that needs it.
    fn load(&mut self, which: Recogniser) -> Result<(&mut Detector, &mut Recognition), String> {
        if self.detector.is_none() {
            self.detector = Some(Detector::read(&self.folders.models)?);
        }
        if !self.recognisers.iter().any(|r| r.which() == which) {
            self.recognisers.push(Recognition::read(self.folders.of(which), which)?);
        }
        let recognition = self.recognisers.iter_mut().find(|r| r.which() == which).expect("read above");
        Ok((self.detector.as_mut().expect("read above"), recognition))
    }

    fn detect(&mut self, picture: &Picture, which: Recogniser, min_score: f32) -> Result<Answer, String> {
        let (detector, recognition) = self.load(which)?;
        let found = detector
            .detect(picture, min_score)
            .map_err(|e| format!("the face detector failed: {e:#}"))?;
        let mut faces = Vec::with_capacity(found.len());
        for detection in found {
            // Landmarks that all coincide cannot be aligned; such a detection
            // is not a face anyone could name.
            let Some(to_square) = align::fit(&detection.landmarks, &align::TEMPLATE) else {
                continue;
            };
            let vector = recognition
                .vector(&align::warp(picture, &to_square))
                .map_err(|e| format!("the face recogniser failed: {e:#}"))?;
            faces.push(Face {
                bbox: detection.bbox,
                landmarks: detection.landmarks,
                score: detection.score,
                vector,
            });
        }
        let answer = Answer {
            model: recognition.version(detector),
            faces,
        };
        // NaN and infinity are not JSON: such a number would be a broken model.
        let finite = answer.faces.iter().all(|f| {
            f.bbox
                .iter()
                .chain(f.landmarks.as_flattened())
                .chain(&f.vector)
                .chain([&f.score])
                .all(|v| v.is_finite())
        });
        if !finite {
            return Err("a model gave a number that is not finite".into());
        }
        Ok(answer)
    }

    /// The vectors of the faces at `landmarks`, in their order: what
    /// [`Models::detect`] gives a face found there, for a face found in a
    /// smaller copy of the picture.
    fn describe(&mut self, picture: &Picture, which: Recogniser, landmarks: &[[[f32; 2]; 5]]) -> Result<Described, String> {
        let (detector, recognition) = self.load(which)?;
        let mut vectors = Vec::with_capacity(landmarks.len());
        for (i, points) in landmarks.iter().enumerate() {
            let to_square = (points.as_flattened().iter().all(|v| v.is_finite()))
                .then(|| align::fit(points, &align::TEMPLATE))
                .flatten()
                .ok_or_else(|| format!("the landmarks of face {i} cannot be aligned"))?;
            let vector = recognition
                .vector(&align::warp(picture, &to_square))
                .map_err(|e| format!("the face recogniser failed: {e:#}"))?;
            if !vector.iter().all(|v| v.is_finite()) {
                return Err("a model gave a number that is not finite".into());
            }
            vectors.push(vector);
        }
        Ok(Described {
            model: recognition.version(detector),
            vectors,
        })
    }
}

fn detect_once(mut models: Models, which: Recogniser, min_score: f32) -> Result<(), String> {
    let mut input = Vec::new();
    std::io::stdin()
        .lock()
        .read_to_end(&mut input)
        .map_err(|e| format!("cannot read stdin: {e}"))?;
    let picture = ppm::parse(&input)?;
    drop(input);
    // Both files are read before the picture is looked at, so that a missing
    // one is said whatever the picture holds.
    models.load(which)?;
    let answer = models.detect(&picture, which, min_score)?;
    write_line(&mut std::io::stdout().lock(), &answer)
}

fn write_line(out: &mut impl Write, answer: &impl Serialize) -> Result<(), String> {
    let json = serde_json::to_vec(answer).map_err(|e| format!("cannot write the answer: {e}"))?;
    out.write_all(&json)
        .and_then(|()| out.write_all(b"\n"))
        .and_then(|()| out.flush())
        .map_err(|e| format!("cannot write the answer: {e}"))
}

/// Answers requests until stdin ends. A request that fails is answered with
/// `{"error": ...}` and the next one is read; input that cannot be split into
/// requests any more ends the program with an error.
fn serve(mut models: Models) -> Result<(), String> {
    let mut input = std::io::stdin().lock();
    let mut out = std::io::stdout().lock();
    loop {
        let mut line = Vec::new();
        let read = (&mut input)
            .take(MAX_REQUEST_LINE)
            .read_until(b'\n', &mut line)
            .map_err(|e| format!("cannot read stdin: {e}"))?;
        if read == 0 {
            return Ok(());
        }
        if line.last() != Some(&b'\n') {
            return Err("a request line is cut short or too long".into());
        }
        let request: Request =
            serde_json::from_slice(&line).map_err(|e| format!("a request is not one this program reads: {e}"))?;
        // Width and height at most MAX_SIDE, and a header.
        if request.bytes > 3 * ppm::MAX_SIDE * ppm::MAX_SIDE + 64 {
            return Err(format!(
                "a request announces {} bytes, more than any picture it takes",
                request.bytes
            ));
        }
        let mut body = vec![0u8; request.bytes];
        input
            .read_exact(&mut body)
            .map_err(|e| format!("cannot read a picture of {} bytes: {e}", request.bytes))?;
        let answered = answer(&mut models, &request, &body);
        drop(body);
        match answered {
            Ok(Ok(json)) => write_line(&mut out, &json)?,
            Ok(Err(json)) => write_line(&mut out, &json)?,
            Err(message) => write_line(&mut out, &serde_json::json!({ "error": message }))?,
        }
    }
}

/// One request's answer: faces (`Ok(Ok)`), vectors (`Ok(Err)`), or why it failed.
fn answer(models: &mut Models, request: &Request, body: &[u8]) -> Result<Result<Answer, Described>, String> {
    let model = |name: &str| {
        Recogniser::ALL
            .into_iter()
            .find(|r| r.name() == name)
            .ok_or_else(|| format!("{name:?} is not sface or edgeface"))
    };
    match (&request.detect, &request.describe, &request.landmarks) {
        (Some(name), None, None) => {
            let min_score = request.min_score.unwrap_or(MIN_SCORE);
            if !(min_score > 0.0 && min_score <= 1.0) {
                return Err(format!("min_score {min_score} is not above 0 and at most 1"));
            }
            let which = model(name)?;
            Ok(Ok(models.detect(&ppm::parse(body)?, which, min_score)?))
        }
        (None, Some(name), Some(landmarks)) if request.min_score.is_none() => {
            let which = model(name)?;
            Ok(Err(models.describe(&ppm::parse(body)?, which, landmarks)?))
        }
        _ => Err("a request has either \"detect\" or \"describe\" with \"landmarks\"".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    fn folders(models: &str, more: Option<&str>) -> Folders {
        Folders {
            models: PathBuf::from(models),
            more: more.map(PathBuf::from),
        }
    }

    #[test]
    fn a_model_missing_from_the_first_folder_is_taken_from_the_second() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let both = Folders {
            models: first.path().to_owned(),
            more: Some(second.path().to_owned()),
        };
        // Looked for each time: the file may come while the program runs.
        assert_eq!(both.of(Recogniser::EdgeFace), second.path());
        std::fs::write(first.path().join(Recogniser::EdgeFace.file()), b"x").unwrap();
        assert_eq!(both.of(Recogniser::EdgeFace), first.path());
        let one = Folders { more: None, ..both };
        assert_eq!(one.of(Recogniser::EdgeFace), first.path());
    }

    #[test]
    fn the_standard_model_and_the_detector_are_never_taken_from_the_second_folder() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for file in [Recogniser::SFace.file(), "face_detection_yunet_2026may.onnx"] {
            std::fs::write(second.path().join(file), b"x").unwrap();
        }
        let both = Folders {
            models: first.path().to_owned(),
            more: Some(second.path().to_owned()),
        };
        assert_eq!(both.of(Recogniser::SFace), first.path());
        let why = Models::new(both).load(Recogniser::EdgeFace).err().unwrap();
        assert!(
            why.contains("face_detection_yunet") && why.contains(&first.path().display().to_string()),
            "{why}"
        );
    }

    #[test]
    fn a_request_names_the_models_folder_and_one_of_the_two_models() {
        let r = parse_args(&args("detect --models /m --model edgeface --min-score 0.75")).unwrap();
        assert_eq!(
            r,
            Command::Detect {
                models: folders("/m", None),
                model: Recogniser::EdgeFace,
                min_score: 0.75
            }
        );
        let r = parse_args(&args("detect --model sface --models /m")).unwrap();
        assert_eq!(
            r,
            Command::Detect {
                models: folders("/m", None),
                model: Recogniser::SFace,
                min_score: MIN_SCORE
            }
        );
        let r = parse_args(&args("serve --models /m")).unwrap();
        assert_eq!(
            r,
            Command::Serve {
                models: folders("/m", None)
            }
        );
    }

    #[test]
    fn a_second_folder_can_be_named_for_both_commands() {
        let r = parse_args(&args("serve --models /m --more-models /n")).unwrap();
        assert_eq!(
            r,
            Command::Serve {
                models: folders("/m", Some("/n"))
            }
        );
        let r = parse_args(&args("detect --more-models /n --models /m --model edgeface")).unwrap();
        assert_eq!(
            r,
            Command::Detect {
                models: folders("/m", Some("/n")),
                model: Recogniser::EdgeFace,
                min_score: MIN_SCORE
            }
        );
    }

    #[test]
    fn anything_else_is_a_usage_error() {
        for line in [
            "",
            "serve --more-models /n",
            "detect",
            "detect --models /m",
            "detect --model sface",
            "detect --models /m --model arcface",
            "detect --models /m --model sface --min-score 0",
            "detect --models /m --model sface --min-score 1.5",
            "detect --models /m --model sface --min-score",
            "detect --models /m --model sface --threads 4",
            "find --models /m --model sface",
            "serve",
            "serve --models /m --model sface",
            "serve --models /m --min-score 0.5",
        ] {
            assert!(parse_args(&args(line)).is_none(), "{line}");
        }
    }
}

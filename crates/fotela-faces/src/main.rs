//! `fotela-faces`: finds the faces in a picture and describes each one as a
//! vector, for fotela.
//!
//! fotela runs this program as a separate process, so that the
//! neural-network runtime is never linked into fotela itself, and a crash or
//! a memory spike while a model runs cannot take fotela down.
//!
//! Contract: `fotela-faces detect --models <dir> --model sface|edgeface
//! [--min-score <0..1>]` reads one binary PPM (P6, 8-bit RGB) from stdin and
//! writes one JSON object to stdout:
//! `{"model": "<name>-<8 hex>", "faces": [{"box": [x, y, w, h],
//! "landmarks": [[x, y] x 5], "score": s, "vector": [...]}]}`, in the
//! picture's pixels, best score first, each vector of unit length.
//! Exit 0 on success, 1 on failure (one line on stderr, nothing on stdout),
//! 2 on a usage error. `fotela-faces --version` prints the version.

mod align;
mod models;
mod ppm;
mod yunet;

use models::{Files, Recogniser};
use serde::Serialize;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

/// Detections scoring below this are not faces. Lower than OpenCV's 0.9:
/// fotela drops weak faces itself, later, with more to go on.
const MIN_SCORE: f32 = 0.6;

const USAGE: &str =
    "usage: fotela-faces detect --models <dir> --model sface|edgeface [--min-score <0..1>] < picture.ppm > faces.json";

struct Request {
    models: PathBuf,
    model: Recogniser,
    min_score: f32,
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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["--version"] {
        println!("fotela-faces {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let Some(request) = parse_args(&args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match run(&request) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("fotela-faces: {message}");
            ExitCode::from(1)
        }
    }
}

fn parse_args(args: &[String]) -> Option<Request> {
    let (command, mut rest) = args.split_first()?;
    if command != "detect" {
        return None;
    }
    let (mut models, mut model, mut min_score) = (None, None, MIN_SCORE);
    while let [flag, value, tail @ ..] = rest {
        match flag.as_str() {
            "--models" => models = Some(PathBuf::from(value)),
            "--model" => model = Some(Recogniser::ALL.into_iter().find(|r| r.name() == value)?),
            "--min-score" => min_score = value.parse().ok().filter(|s: &f32| *s > 0.0 && *s <= 1.0)?,
            _ => return None,
        }
        rest = tail;
    }
    if !rest.is_empty() {
        return None;
    }
    Some(Request {
        models: models?,
        model: model?,
        min_score,
    })
}

fn run(request: &Request) -> Result<(), String> {
    let mut input = Vec::new();
    std::io::stdin()
        .lock()
        .read_to_end(&mut input)
        .map_err(|e| format!("cannot read stdin: {e}"))?;
    let picture = ppm::parse(&input)?;
    drop(input);
    let files = Files::read(&request.models, request.model)?;
    let found = files
        .detect(&picture, request.min_score)
        .map_err(|e| format!("the face detector failed: {e:#}"))?;
    let mut faces = Vec::with_capacity(found.len());
    if !found.is_empty() {
        let recognise = files
            .recogniser()
            .map_err(|e| format!("cannot load {}: {e:#}", request.model.file()))?;
        for detection in found {
            // Landmarks that all coincide cannot be aligned; such a detection
            // is not a face anyone could name.
            let Some(to_square) = align::fit(&detection.landmarks, &align::TEMPLATE) else {
                continue;
            };
            let crop = align::warp(&picture, &to_square);
            let vector = recognise
                .vector(&crop)
                .map_err(|e| format!("the face recogniser failed: {e:#}"))?;
            faces.push(Face {
                bbox: detection.bbox,
                landmarks: detection.landmarks,
                score: detection.score,
                vector,
            });
        }
    }
    let answer = Answer {
        model: files.version(),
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
    let json = serde_json::to_vec(&answer).map_err(|e| format!("cannot write the answer: {e}"))?;
    let mut out = std::io::stdout().lock();
    out.write_all(&json)
        .and_then(|()| out.write_all(b"\n"))
        .and_then(|()| out.flush())
        .map_err(|e| format!("cannot write the answer: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn a_request_names_the_models_folder_and_one_of_the_two_models() {
        let r = parse_args(&args("detect --models /m --model edgeface --min-score 0.75")).unwrap();
        assert_eq!(
            (r.models, r.model, r.min_score),
            (PathBuf::from("/m"), Recogniser::EdgeFace, 0.75)
        );
        let r = parse_args(&args("detect --model sface --models /m")).unwrap();
        assert_eq!((r.model, r.min_score), (Recogniser::SFace, MIN_SCORE));
    }

    #[test]
    fn anything_else_is_a_usage_error() {
        for line in [
            "",
            "detect",
            "detect --models /m",
            "detect --model sface",
            "detect --models /m --model arcface",
            "detect --models /m --model sface --min-score 0",
            "detect --models /m --model sface --min-score 1.5",
            "detect --models /m --model sface --min-score",
            "detect --models /m --model sface --threads 4",
            "find --models /m --model sface",
        ] {
            assert!(parse_args(&args(line)).is_none(), "{line}");
        }
    }
}

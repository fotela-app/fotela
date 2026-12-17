//! `fotela-search`: turns photos and search text into vectors, for fotela's
//! search.
//!
//! fotela runs this program as a separate process, so that the
//! neural-network runtime is never linked into fotela itself, and a crash or
//! a memory spike while a model runs cannot take fotela down.
//!
//! Contract (`README.md` has it in full):
//!
//! - `fotela-search serve --model <dir> [--low-priority]` reads the pack in
//!   `<dir>` (its `pack.json`), loads its model, and answers requests on
//!   stdin until it ends. Each request is one line of JSON, followed by
//!   `bytes` bytes when it says so; each answer is one line of JSON:
//!   - `{"hello": 1}`: `{"identity": "<id>-<8 hex>", "dim": n, "name": "..."}`;
//!   - `{"photo": [width, height], "bytes": width × height × 3}` and the
//!     photo's pixels, upright, RGB, rows top to bottom:
//!     `{"identity": ..., "vector": [...]}`, of unit length;
//!   - `{"text": "..."}`: the same for a search text;
//!   - `{"speed": {"threads": n, "busy": 0..1}}`: `{"speed": {...}}`, the
//!     speed for the photos from now on;
//!   - a request that fails is answered `{"error": "..."}`.
//! - `fotela-search --version` prints the version.

mod eg2;
mod family;
mod pack;
mod resize;
mod speed;

use serde::Deserialize;
use speed::Speed;
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

/// The longest request line `serve` reads.
const MAX_REQUEST_LINE: u64 = 1 << 16;
/// The longest side of a photo it takes: fotela sends 1440 pixels.
const MAX_SIDE: usize = 4096;
/// The longest search text, in bytes.
const MAX_TEXT: usize = 4096;

const USAGE: &str = "usage: fotela-search serve --model <dir> [--low-priority]";

#[derive(Debug, PartialEq)]
struct Serve {
    model: PathBuf,
    low_priority: bool,
}

/// One request; exactly one of its kinds.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    hello: Option<u32>,
    photo: Option<[usize; 2]>,
    text: Option<String>,
    speed: Option<SpeedRequest>,
    #[serde(default)]
    bytes: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpeedRequest {
    threads: usize,
    busy: f64,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["--version"] {
        println!("fotela-search {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let Some(command) = parse_args(&args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match serve(&command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("fotela-search: {message}");
            ExitCode::from(1)
        }
    }
}

fn parse_args(args: &[String]) -> Option<Serve> {
    let (command, mut rest) = args.split_first()?;
    if command != "serve" {
        return None;
    }
    let (mut model, mut low_priority) = (None, false);
    loop {
        match rest {
            [flag, value, tail @ ..] if flag == "--model" => {
                model = Some(PathBuf::from(value));
                rest = tail;
            }
            [flag, tail @ ..] if flag == "--low-priority" => {
                low_priority = true;
                rest = tail;
            }
            [] => break,
            _ => return None,
        }
    }
    Some(Serve {
        model: model?,
        low_priority,
    })
}

fn serve(command: &Serve) -> Result<(), String> {
    if command.low_priority {
        speed::lower_priority()?;
    }
    let pack = pack::Pack::open(&command.model)?;
    let mut speed = Speed::default();
    speed.apply();
    let mut model = family::open(&pack)?;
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
        if request.bytes > MAX_SIDE * MAX_SIDE * 3 {
            return Err(format!(
                "a request announces {} bytes, more than any photo it takes",
                request.bytes
            ));
        }
        let mut body = vec![0u8; request.bytes];
        input
            .read_exact(&mut body)
            .map_err(|e| format!("cannot read {} bytes: {e}", request.bytes))?;
        let started = Instant::now();
        let answer = match answer(&pack, model.as_mut(), &mut speed, &request, &body) {
            Ok(json) => json,
            Err(message) => serde_json::json!({ "error": message }),
        };
        drop(body);
        let mut bytes = serde_json::to_vec(&answer).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        out.write_all(&bytes)
            .and_then(|()| out.flush())
            .map_err(|e| format!("cannot write an answer: {e}"))?;
        if request.photo.is_some() {
            std::thread::sleep(speed.rest_after(started.elapsed()));
        }
    }
}

fn answer(
    pack: &pack::Pack,
    model: &mut dyn family::Family,
    speed: &mut Speed,
    request: &Request,
    body: &[u8],
) -> Result<serde_json::Value, String> {
    let vector = |v: Vec<f32>| serde_json::json!({ "identity": pack.identity, "vector": v });
    match request {
        Request {
            hello: Some(1),
            photo: None,
            text: None,
            speed: None,
            bytes: 0,
        } => Ok(serde_json::json!({ "identity": pack.identity, "dim": pack.manifest.dim, "name": pack.manifest.name })),
        Request {
            hello: None,
            photo: Some([width, height]),
            text: None,
            speed: None,
            bytes,
        } => {
            let (width, height) = (*width, *height);
            if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE || *bytes != width * height * 3 {
                return Err(format!(
                    "a {width} x {height} photo of {bytes} bytes is refused; each side must be 1 to {MAX_SIDE}"
                ));
            }
            Ok(vector(model.embed_photo(body, width, height)?))
        }
        Request {
            hello: None,
            photo: None,
            text: Some(text),
            speed: None,
            bytes: 0,
        } => {
            if text.trim().is_empty() || text.len() > MAX_TEXT {
                return Err(format!("a text must have 1 to {MAX_TEXT} bytes"));
            }
            Ok(vector(model.embed_text(text)?))
        }
        Request {
            hello: None,
            photo: None,
            text: None,
            speed: Some(asked),
            bytes: 0,
        } => {
            *speed = Speed::new(asked.threads, asked.busy)?;
            speed.apply();
            Ok(serde_json::json!({ "speed": { "threads": speed.threads, "busy": speed.busy } }))
        }
        _ => Err("a request has one of hello, photo (with its bytes), text or speed".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn serve_takes_a_model_folder_and_may_take_the_lowest_priority() {
        assert_eq!(
            parse_args(&args("serve --model /m")),
            Some(Serve {
                model: "/m".into(),
                low_priority: false
            })
        );
        assert_eq!(
            parse_args(&args("serve --low-priority --model /m")),
            Some(Serve {
                model: "/m".into(),
                low_priority: true
            })
        );
        assert_eq!(parse_args(&args("serve")), None);
        assert_eq!(parse_args(&args("serve --model")), None);
        assert_eq!(parse_args(&args("embed --model /m")), None);
        assert_eq!(parse_args(&args("serve --model /m --other")), None);
    }
}

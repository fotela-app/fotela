//! `fotela-search`: turns photos and search text into vectors, for fotela's
//! search.
//!
//! fotela runs this program as a separate process, so that the
//! neural-network runtime is never linked into fotela itself, and a crash or
//! a memory spike while a model runs cannot take fotela down. The same
//! program runs on another computer when fotela is told to use one; only
//! the stream its requests come over differs.
//!
//! Contract (`README.md` has it in full):
//!
//! - `fotela-search serve --models <dir> [--low-priority]` answers requests
//!   on stdin until it ends, using the packs installed in `<dir>`. Each
//!   request is one line of JSON, followed by `bytes` bytes when it says so;
//!   each answer is one line of JSON:
//!   - `{"hello": 1}`: the helper's version, its computer's memory and the
//!     packs it knows, each with its identity, those of the pipelines kept
//!     from before (`previous`) and whether it is installed;
//!   - `{"load": "<id>"}`: loads that pack: `{"identity", "dim"}`; with
//!     `"identity"`, under one of `previous`; with `"texts_only": true`,
//!     without its photo encoder, for less memory: it then takes no photo;
//!   - `{"photo": [width, height], "bytes": width × height × 3}` and the
//!     photo's pixels, upright, RGB, rows top to bottom:
//!     `{"identity", "vector"}`, of unit length;
//!   - `{"text": "..."}`: the same for a search text;
//!   - `{"threads": n}`: the threads of the matrix products from now on;
//!   - `{"remove": "<id>"}`: removes that pack's folder (let go first when
//!     it is in use): `{"removed": true}`, or `false` when it was not there;
//!   - `{"download": "<id>"}`: downloads that pack from its fixed addresses
//!     and installs it, each file checked against its SHA-256 (design 3b):
//!     `{"progress": {"done", "total"}}` about every second, then
//!     `{"downloaded": "<id>", "identity"}`; ending the session cancels it;
//!   - a request that fails is answered `{"error": "..."}`.
//! - `fotela-search serve --listen <address> --models <dir>` is the same
//!   helper for fotela on another computer, over TLS 1.3 (`listen.rs`): it
//!   prints the pairing code that fotela's administrator gives fotela.
//! - `fotela-search serve --listen <address> --models <dir> --shared` is one
//!   model for the fotelas of several households, over the same TLS
//!   (`shared.rs`): search texts only, each household known by its own token.
//! - `fotela-search household add|remove <label> --models <dir>` and
//!   `household list` say which households a shared helper answers; `add`
//!   prints the household's pairing code, once.
//! - `fotela-search pair --models <dir> [--reset]` prints the pairing code
//!   again; `--reset` makes a new token, which unpairs every fotela that had
//!   the old one.
//! - `fotela-search install --models <dir> <file>…` installs the pack whose
//!   files are given, each checked against its SHA-256.
//! - `fotela-search download --models <dir> <id>` downloads and installs a
//!   pack, as `{"download"}` does.
//! - `fotela-search --version` prints the version.

mod download;
mod eg2;
mod family;
mod households;
mod listen;
mod pack;
mod resize;
mod shared;
mod speed;
mod texts;

use serde::Deserialize;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The longest request line `serve` reads.
const MAX_REQUEST_LINE: u64 = 1 << 16;
/// The longest side of a photo it takes: fotela sends 1440 pixels.
const MAX_SIDE: usize = 4096;
/// The longest search text, in bytes.
const MAX_TEXT: usize = 4096;

const USAGE: &str = "usage: fotela-search serve --models <dir> [--low-priority]
       fotela-search serve --listen <address> --models <dir> [--shared]
       fotela-search household add|remove <label> --models <dir>
       fotela-search household list --models <dir>
       fotela-search pair --models <dir> [--reset]
       fotela-search install --models <dir> <file>...
       fotela-search download --models <dir> <id>
       fotela-search --version";

#[derive(Debug, PartialEq)]
enum Command {
    Serve {
        models: PathBuf,
        low_priority: bool,
    },
    /// The model process of a shared helper; started by its front only.
    Texts {
        models: PathBuf,
    },
    Listen {
        address: String,
        models: PathBuf,
        shared: bool,
    },
    Household {
        models: PathBuf,
        change: Change,
    },
    Pair {
        models: PathBuf,
        reset: bool,
    },
    Install {
        models: PathBuf,
        files: Vec<PathBuf>,
    },
    Download {
        models: PathBuf,
        id: String,
    },
}

#[derive(Debug, PartialEq)]
enum Change {
    Add(String),
    Remove(String),
    List,
}

/// One request; exactly one of its kinds.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Request {
    hello: Option<u32>,
    load: Option<String>,
    /// With `load`: one of the pack's identities (a pipeline kept from before); else its own.
    identity: Option<String>,
    /// With `load`: only texts will be asked, so the photo encoder is left out.
    #[serde(default)]
    texts_only: bool,
    photo: Option<[usize; 2]>,
    text: Option<String>,
    threads: Option<usize>,
    remove: Option<String>,
    download: Option<String>,
    #[serde(default)]
    bytes: usize,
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
    let done = match command {
        Command::Serve { models, low_priority } => serve(&models, low_priority),
        Command::Texts { models } => texts::serve(&models),
        Command::Listen { address, models, shared } => std::env::current_exe()
            .map_err(|e| format!("this program cannot be found to run for each connection: {e}"))
            .and_then(|helper| {
                if shared {
                    shared::listen(&address, &models, &helper)
                } else {
                    listen::listen(&address, &models, &helper)
                }
            }),
        Command::Household { models, change } => household(&models, change),
        Command::Pair { models, reset } => {
            let identity = if reset {
                listen::Identity::reset_token(&models)
            } else {
                listen::Identity::load_or_make(&models)
            };
            identity.map(|identity| println!("pairing code: {}", identity.code()))
        }
        Command::Install { models, files } => pack::install_from(&models, &files).map(|known| {
            let answer = serde_json::json!({ "installed": known.id, "identity": known.identity() });
            println!("{answer}");
        }),
        Command::Download { models, id } => {
            let mut said = Said::default();
            download(&models, &id, &mut |done, total| {
                if said.due(done, total) {
                    eprintln!("{id}: {} of {} MB", done >> 20, total >> 20);
                }
                Ok(())
            })
            .map(|answer| println!("{answer}"))
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("fotela-search: {message}");
            ExitCode::from(1)
        }
    }
}

/// Which households a shared helper answers. A pairing code is printed when its household is
/// added and never again: only the token's hash is kept.
fn household(models: &Path, change: Change) -> Result<(), String> {
    match change {
        Change::Add(label) => {
            let identity = listen::Identity::load_or_make(models)?;
            let token = households::add(models, &label)?;
            println!("pairing code: {}", identity.code_for(&token));
        }
        Change::Remove(label) => {
            households::remove(models, &label)?;
            println!("removed: {label}");
        }
        Change::List => {
            for label in households::labels(models)? {
                println!("{label}");
            }
        }
    }
    Ok(())
}

/// `household add|remove <label>` or `household list`, with `--models <dir>` anywhere after.
fn parse_household(args: &[String]) -> Option<Command> {
    let (verb, mut rest) = args.split_first()?;
    let (mut models, mut label) = (None, None);
    loop {
        match rest {
            [flag, value, tail @ ..] if flag == "--models" => {
                models = Some(PathBuf::from(value));
                rest = tail;
            }
            [word, tail @ ..] if !word.starts_with("--") && label.is_none() => {
                label = Some(word.clone());
                rest = tail;
            }
            [] => break,
            _ => return None,
        }
    }
    let change = match (verb.as_str(), label) {
        ("add", Some(label)) => Change::Add(label),
        ("remove", Some(label)) => Change::Remove(label),
        ("list", None) => Change::List,
        _ => return None,
    };
    Some(Command::Household { models: models?, change })
}

fn parse_args(args: &[String]) -> Option<Command> {
    let (command, mut rest) = args.split_first()?;
    if command == "household" {
        return parse_household(rest);
    }
    let (mut shared, mut texts) = (false, false);
    let (mut models, mut low_priority, mut files) = (None, false, Vec::new());
    let (mut address, mut reset) = (None, false);
    loop {
        match rest {
            [flag, value, tail @ ..] if flag == "--models" => {
                models = Some(PathBuf::from(value));
                rest = tail;
            }
            [flag, value, tail @ ..] if flag == "--listen" && command == "serve" => {
                address = Some(value.clone());
                rest = tail;
            }
            [flag, tail @ ..] if flag == "--shared" && command == "serve" => {
                shared = true;
                rest = tail;
            }
            [flag, tail @ ..] if flag == "--texts" && command == "serve" => {
                texts = true;
                rest = tail;
            }
            [flag, tail @ ..] if flag == "--reset" && command == "pair" => {
                reset = true;
                rest = tail;
            }
            [flag, tail @ ..] if flag == "--low-priority" && command == "serve" => {
                low_priority = true;
                rest = tail;
            }
            [file, tail @ ..] if (command == "install" || command == "download") && !file.starts_with("--") => {
                files.push(PathBuf::from(file));
                rest = tail;
            }
            [] => break,
            _ => return None,
        }
    }
    match command.as_str() {
        // The priority is each connection's, as fotela asks.
        "serve" if address.is_some() && !low_priority && !texts => Some(Command::Listen {
            address: address?,
            models: models?,
            shared,
        }),
        "serve" if address.is_some() || shared || (texts && low_priority) => None,
        "serve" if texts => Some(Command::Texts { models: models? }),
        "pair" => Some(Command::Pair { models: models?, reset }),
        "serve" => Some(Command::Serve {
            models: models?,
            low_priority,
        }),
        "install" if !files.is_empty() => Some(Command::Install { models: models?, files }),
        "download" if files.len() == 1 => Some(Command::Download {
            models: models?,
            id: files.pop()?.to_string_lossy().into_owned(),
        }),
        _ => None,
    }
}

/// The pack in use.
struct Loaded {
    pack: pack::Pack,
    model: Box<dyn family::Family>,
    texts_only: bool,
}

fn serve(models: &Path, low_priority: bool) -> Result<(), String> {
    if low_priority {
        speed::lower_priority()?;
    }
    speed::set_threads(1)?;
    let mut loaded: Option<Loaded> = None;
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
        let answer = match &request.download {
            // Answered with its progress as it goes; ending the session (fotela kills the process,
            // or closes the connection) cancels it, as does a progress line that cannot be written.
            Some(id) if kinds_of(&request) == 1 => {
                let mut said = Said::default();
                download(models, id, &mut |done, total| {
                    if said.due(done, total) {
                        send(&mut out, &serde_json::json!({ "progress": { "done": done, "total": total } }))?;
                    }
                    Ok(())
                })
            }
            _ => answer(models, &mut loaded, &request, &body),
        }
        .unwrap_or_else(|message| serde_json::json!({ "error": message }));
        send(&mut out, &answer)?;
    }
}

fn send(out: &mut impl Write, answer: &serde_json::Value) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(answer).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    out.write_all(&bytes)
        .and_then(|()| out.flush())
        .map_err(|e| format!("cannot write an answer: {e}"))
}

/// When a download's progress is said: at its start, about every second, and at its end.
#[derive(Default)]
struct Said(Option<std::time::Instant>);

impl Said {
    fn due(&mut self, done: u64, total: u64) -> bool {
        let now = std::time::Instant::now();
        let due = done == total
            || self
                .0
                .is_none_or(|last| now.duration_since(last) >= std::time::Duration::from_secs(1));
        if due {
            self.0 = Some(now);
        }
        due
    }
}

/// Downloads and installs the pack `id`: its answer.
fn download(
    models: &Path,
    id: &str,
    progress: &mut dyn FnMut(u64, u64) -> Result<(), String>,
) -> Result<serde_json::Value, String> {
    let known = pack::Known::find(id)?;
    download::download(models, known, &download::Source::system()?, progress)?;
    Ok(serde_json::json!({ "downloaded": known.id, "identity": known.identity() }))
}

/// How many kinds a request names; one is right.
fn kinds_of(request: &Request) -> usize {
    [
        request.hello.is_some(),
        request.load.is_some(),
        request.photo.is_some(),
        request.text.is_some(),
        request.threads.is_some(),
        request.remove.is_some(),
        request.download.is_some(),
    ]
    .iter()
    .filter(|k| **k)
    .count()
}

fn answer(models: &Path, loaded: &mut Option<Loaded>, request: &Request, body: &[u8]) -> Result<serde_json::Value, String> {
    if kinds_of(request) != 1
        || request.download.is_some()
        || (request.photo.is_none() && request.bytes != 0)
        || (request.load.is_none() && (request.identity.is_some() || request.texts_only))
    {
        return Err("a request has one of hello, load, photo (with its bytes), text, threads, remove or download".into());
    }
    if let Some(id) = &request.remove {
        let known = pack::Known::find(id)?;
        if loaded.as_ref().is_some_and(|l| l.pack.known.id == known.id) {
            *loaded = None;
        }
        return Ok(serde_json::json!({ "removed": pack::remove(models, known)? }));
    }
    if request.hello.is_some() {
        return Ok(hello(models));
    }
    if let Some(id) = &request.load {
        let identity = match &request.identity {
            Some(identity) => identity.clone(),
            None => pack::Known::find(id)?.identity(),
        };
        if loaded
            .as_ref()
            .is_none_or(|l| l.pack.known.id != id || l.pack.identity != identity || l.texts_only != request.texts_only)
        {
            // The one in use is let go first: two would not fit in memory.
            *loaded = None;
            let pack = pack::Pack::open_as(models, id, &identity)?;
            let model = family::open(&pack, request.texts_only)?;
            *loaded = Some(Loaded {
                pack,
                model,
                texts_only: request.texts_only,
            });
        }
        let l = loaded.as_ref().ok_or("no pack is loaded")?;
        return Ok(serde_json::json!({ "identity": l.pack.identity, "dim": l.pack.known.dim }));
    }
    if let Some(threads) = request.threads {
        speed::set_threads(threads)?;
        return Ok(serde_json::json!({ "threads": threads }));
    }
    let l = loaded.as_mut().ok_or("no pack is loaded: send load first")?;
    let vector = if let Some([width, height]) = request.photo {
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE || request.bytes != width * height * 3 {
            return Err(format!(
                "a {width} x {height} photo of {} bytes is refused; each side must be 1 to {MAX_SIDE}",
                request.bytes
            ));
        }
        l.model.embed_photo(body, width, height)?
    } else {
        let text = request.text.as_deref().unwrap_or_default();
        if text.trim().is_empty() || text.len() > MAX_TEXT {
            return Err(format!("a text must have 1 to {MAX_TEXT} bytes"));
        }
        l.model.embed_text(text)?
    };
    Ok(serde_json::json!({ "identity": l.pack.identity, "vector": vector }))
}

/// What the helper says of itself and of its packs in `models`.
fn hello(models: &Path) -> serde_json::Value {
    let packs: Vec<_> = pack::KNOWN
        .iter()
        .map(|k| {
            serde_json::json!({
                "id": k.id,
                "name": k.name,
                "family": k.family,
                "dim": k.dim,
                "licence": k.licence,
                "size": k.size(),
                "identity": k.identity(),
                "previous": k.previous(),
                "installed": k.installed(models),
                "replaced_by": k.replaced_by,
                "files": k.files.iter().map(|f| f.name).collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::json!({
        "helper": env!("CARGO_PKG_VERSION"),
        "pipeline": pack::PIPELINE,
        "memory": memory(),
        "slow_cpu": slow_cpu(),
        "loads_texts_only": true,
        "packs": packs,
    })
}

/// The memory of the computer this runs on, or of its container when that has less: fotela keeps
/// two models from being in memory together below 8 GB.
fn memory() -> u64 {
    use sysinfo::{MemoryRefreshKind, RefreshKind, System};
    let system = System::new_with_specifics(RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram()));
    let total = system.total_memory();
    match system.cgroup_limits() {
        Some(limits) if limits.total_memory > 0 => total.min(limits.total_memory),
        _ => total,
    }
}

/// Whether the processor lacks what the model needs to run at full speed: on x86_64 the matrix
/// products have their fast kernels only with both AVX2 and FMA (`tract-linalg`'s `fma` tier).
/// Every other processor this is built for has what its kernels need.
#[cfg(target_arch = "x86_64")]
fn slow_cpu() -> bool {
    !(std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma"))
}

#[cfg(not(target_arch = "x86_64"))]
fn slow_cpu() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn download_takes_a_models_folder_and_one_pack() {
        assert_eq!(
            parse_args(&args("download --models /m eg2")),
            Some(Command::Download {
                models: "/m".into(),
                id: "eg2".into()
            })
        );
        assert_eq!(parse_args(&args("download --models /m")), None);
        assert_eq!(parse_args(&args("download --models /m eg2 b")), None);
        assert_eq!(parse_args(&args("download eg2")), None);
    }

    #[test]
    fn serve_takes_a_models_folder_and_may_take_the_lowest_priority() {
        let serve = |low_priority| Command::Serve {
            models: "/m".into(),
            low_priority,
        };
        assert_eq!(parse_args(&args("serve --models /m")), Some(serve(false)));
        assert_eq!(parse_args(&args("serve --low-priority --models /m")), Some(serve(true)));
        assert_eq!(parse_args(&args("serve")), None);
        assert_eq!(parse_args(&args("serve --models")), None);
        assert_eq!(parse_args(&args("embed --models /m")), None);
        assert_eq!(parse_args(&args("serve --models /m --other")), None);
        assert_eq!(parse_args(&args("serve --models /m a.onnx")), None);
        assert_eq!(
            parse_args(&args("serve --listen 0.0.0.0:8471 --models /m")),
            Some(Command::Listen {
                address: "0.0.0.0:8471".into(),
                models: "/m".into(),
                shared: false
            })
        );
        assert_eq!(parse_args(&args("serve --listen 0.0.0.0:8471")), None);
        assert_eq!(parse_args(&args("serve --listen a:1 --models /m --low-priority")), None);
        assert_eq!(
            parse_args(&args("pair --models /m --reset")),
            Some(Command::Pair {
                models: "/m".into(),
                reset: true
            })
        );
        assert_eq!(parse_args(&args("pair --models /m --listen a:1")), None);
    }

    #[test]
    fn a_shared_helper_listens_and_its_households_are_added_removed_and_listed() {
        let shared = Command::Listen {
            address: "a:1".into(),
            models: "/m".into(),
            shared: true,
        };
        assert_eq!(parse_args(&args("serve --listen a:1 --models /m --shared")), Some(shared));
        assert_eq!(parse_args(&args("serve --models /m --shared")), None, "only over --listen");
        assert_eq!(
            parse_args(&args("serve --models /m --texts")),
            Some(Command::Texts { models: "/m".into() })
        );
        assert_eq!(parse_args(&args("serve --listen a:1 --models /m --texts")), None);
        let household = |change| {
            Some(Command::Household {
                models: "/m".into(),
                change,
            })
        };
        assert_eq!(
            parse_args(&args("household add one --models /m")),
            household(Change::Add("one".into()))
        );
        assert_eq!(
            parse_args(&args("household remove --models /m one")),
            household(Change::Remove("one".into()))
        );
        assert_eq!(parse_args(&args("household list --models /m")), household(Change::List));
        for wrong in [
            "household",
            "household add --models /m",
            "household add a b --models /m",
            "household list a --models /m",
            "household add a",
        ] {
            assert_eq!(parse_args(&args(wrong)), None, "{wrong}");
        }
    }

    #[test]
    fn install_takes_a_models_folder_and_files() {
        assert_eq!(
            parse_args(&args("install --models /m a.onnx b.json")),
            Some(Command::Install {
                models: "/m".into(),
                files: vec!["a.onnx".into(), "b.json".into()]
            })
        );
        assert_eq!(parse_args(&args("install --models /m")), None);
        assert_eq!(parse_args(&args("install --low-priority --models /m a")), None);
    }

    #[test]
    fn a_request_of_two_kinds_or_with_no_pack_loaded_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut loaded = None;
        let two = Request {
            hello: Some(1),
            threads: Some(2),
            ..Request::default()
        };
        assert!(answer(dir.path(), &mut loaded, &two, &[]).is_err());
        let text = Request {
            text: Some("a dog".into()),
            ..Request::default()
        };
        assert!(
            answer(dir.path(), &mut loaded, &text, &[])
                .unwrap_err()
                .contains("no pack is loaded")
        );
        let load = Request {
            load: Some("eg2".into()),
            ..Request::default()
        };
        assert!(
            answer(dir.path(), &mut loaded, &load, &[])
                .unwrap_err()
                .contains("not installed")
        );
        let hello = Request {
            hello: Some(1),
            ..Request::default()
        };
        let packs = answer(dir.path(), &mut loaded, &hello, &[]).unwrap();
        assert_eq!(packs["packs"][0]["id"], "eg2q8");
        assert_eq!(packs["packs"][1]["replaced_by"], "eg2q8", "{packs}");
        assert_eq!(packs["packs"][0]["installed"], false);
        assert_eq!(
            packs["packs"][0]["previous"],
            serde_json::json!(pack::Known::find("eg2").unwrap().previous())
        );
        assert!(packs["memory"].as_u64().is_some_and(|m| m > 0), "{packs}");
        assert_eq!(packs["slow_cpu"], slow_cpu(), "{packs}");
        assert_eq!(packs["loads_texts_only"], true);
        let alone = Request {
            text: Some("a dog".into()),
            texts_only: true,
            ..Request::default()
        };
        let refused = answer(dir.path(), &mut loaded, &alone, &[]).unwrap_err();
        assert!(
            refused.contains("a request has one of"),
            "texts_only goes with load: {refused}"
        );
    }

    #[test]
    fn a_pack_is_loaded_under_its_own_identity_or_one_kept_from_before_and_no_other() {
        let dir = tempfile::tempdir().unwrap();
        let mut loaded = None;
        let load = |identity: &str| Request {
            load: Some("eg2".into()),
            identity: Some(identity.into()),
            ..Request::default()
        };
        let refused = answer(dir.path(), &mut loaded, &load("eg2-00000000"), &[]).unwrap_err();
        assert!(refused.contains("cannot load eg2-00000000"), "{refused}");
        // Its own identity is known; the pack is not installed here.
        let own = pack::Known::find("eg2").unwrap().identity();
        let refused = answer(dir.path(), &mut loaded, &load(&own), &[]).unwrap_err();
        assert!(refused.contains("not installed"), "{refused}");
        let alone = Request {
            identity: Some(own),
            ..Request::default()
        };
        assert!(
            answer(dir.path(), &mut loaded, &alone, &[]).is_err(),
            "an identity goes with load"
        );
    }
}

//! `fotela-worker`: makes the thumbnails, faces and search vectors of photos for fotela on another
//! computer (OpenSpec `derived-workers`). `README.md` says how to run it.

mod front;
mod households;
mod identity;
mod places;
mod quiet;
mod session;
mod work;

use identity::Identity;
use std::ffi::OsString;
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

const USAGE: &str =
    "usage: fotela-worker serve --listen <address> --data <folder> [--models <folder>] [--places <n>] [--each <n>]
       fotela-worker household add <name> --data <folder>
       fotela-worker household remove <name> --data <folder>
       fotela-worker household list --data <folder>
       fotela-worker --version";

/// Finding out what works loads every model once.
const FINDS_OUT_WITHIN: Duration = Duration::from_secs(600);

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // Before the memory of this process is closed to others, as on Linux its own path is then too.
    let exe = std::env::current_exe();
    quiet::leave_no_traces();
    let Some(mut args) = Args::parse(args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let words: Vec<String> = std::mem::take(&mut args.words);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let done = match words.as_slice() {
        ["--version"] => {
            println!("fotela-worker {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["serve"] => exe.map_err(|e| e.to_string()).and_then(|exe| serve(args, &exe)),
        ["household", "add", name] => args.data().and_then(|data| {
            let identity = Identity::load_or_make(&data)?;
            let token = households::add(&data, name)?;
            println!("pairing code: {}", identity.code_for(&token));
            Ok(())
        }),
        ["household", "remove", name] => args.data().and_then(|data| {
            households::remove(&data, name)?;
            println!("removed: {name}");
            Ok(())
        }),
        ["household", "list"] => args.data().and_then(|data| {
            for name in households::labels(&data)? {
                println!("{name}");
            }
            Ok(())
        }),
        // The front's own: what works here, and the process of a session.
        ["can"] => say_can(args.models.as_deref()),
        ["work", can, front] => serde_json::from_str(can).map_err(|e| e.to_string()).and_then(|can| {
            session::end_with_the_front(front.parse().map_err(|_| USAGE)?);
            work::serve(can, args.models)
        }),
        _ => Err(USAGE.to_owned()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("fotela-worker: {why}");
            ExitCode::FAILURE
        }
    }
}

#[derive(Default)]
struct Args {
    words: Vec<String>,
    listen: Option<String>,
    data: Option<PathBuf>,
    models: Option<PathBuf>,
    places: Option<usize>,
    each: Option<usize>,
}

impl Args {
    fn parse(args: Vec<OsString>) -> Option<Args> {
        let mut found = Args::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let text = arg.to_str()?;
            match text {
                "--listen" => found.listen = Some(args.next()?.into_string().ok()?),
                "--data" => found.data = Some(args.next()?.into()),
                "--models" => found.models = Some(args.next()?.into()),
                "--places" | "--each" => {
                    let n = args.next()?.to_str()?.parse().ok().filter(|n| (1..=64).contains(n))?;
                    *(if text == "--places" {
                        &mut found.places
                    } else {
                        &mut found.each
                    }) = Some(n);
                }
                "--version" => found.words.push(arg.into_string().ok()?),
                _ if text.starts_with("--") => return None,
                _ => found.words.push(arg.into_string().ok()?),
            }
        }
        Some(found)
    }

    fn data(&self) -> Result<PathBuf, String> {
        self.data.clone().ok_or_else(|| USAGE.to_owned())
    }
}

fn say_can(models: Option<&Path>) -> Result<(), String> {
    let line = serde_json::to_string(&work::can(models)).map_err(|e| e.to_string())?;
    println!("{line}");
    Ok(())
}

fn serve(args: Args, exe: &Path) -> Result<(), String> {
    let address = args.listen.clone().ok_or(USAGE)?;
    let data = args.data()?;
    let absolute = |path: &Path| std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()));
    let data = absolute(&data)?;
    // A session's process runs in its scratch folder.
    let models = args.models.as_deref().map(absolute).transpose()?;
    let identity = Identity::load_or_make(&data)?;
    let scratch = data.join("scratch");
    // Kept to the end: another worker must not clear these folders.
    let _mine = session::clear_scratch(&scratch)?;
    session::adopt()?;
    let listener = TcpListener::bind(&address).map_err(|e| format!("cannot listen on {address}: {e}"))?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?;

    let with_models = |mut args: Vec<OsString>| {
        if let Some(models) = &models {
            args.extend(["--models".into(), models.clone().into_os_string()]);
        }
        session::Program {
            program: exe.to_path_buf(),
            args,
            scratch: scratch.clone(),
        }
    };
    let line = session::ask_once(&with_models(vec!["can".into()]), FINDS_OUT_WITHIN)?;
    let can: fotela_job::Can = serde_json::from_slice(&line).map_err(|e| e.to_string())?;
    let line = String::from_utf8(line).map_err(|e| e.to_string())?;
    let program = with_models(vec![
        "work".into(),
        line.trim_end().into(),
        std::process::id().to_string().into(),
    ]);

    let places = args.places.unwrap_or(1);
    {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "fotela-worker: listening on {bound}");
        let _ = writeln!(out, "reads: {}", can.types.join(", "));
        let none = |list: Vec<String>| if list.is_empty() { "none".into() } else { list.join(", ") };
        let _ = writeln!(out, "face models: {}", none(can.faces.clone()));
        let _ = writeln!(
            out,
            "search models: {}",
            none(can.search.iter().map(|p| p.identity.clone()).collect())
        );
        let _ = writeln!(
            out,
            "{} household(s): add one with fotela-worker household add <name> --data <folder>",
            households::labels(&data)?.len()
        );
        if places > 1 {
            let _ = writeln!(
                out,
                "{places} places: households who do not trust each other need a worker with one place each, in containers of their own"
            );
        }
        let _ = out.flush();
    }
    let places = places::Places::new(places, args.each.unwrap_or(places), fotela_job::TURN);
    let front = front::Front::new(&identity, data, program, can, places, front::PATIENCE)?;
    front::serve(&listener, &Arc::new(front));
    Ok(())
}

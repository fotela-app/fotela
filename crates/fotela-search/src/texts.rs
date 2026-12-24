//! The model process of a shared helper (`shared.rs`): search texts only, for the front that
//! started it. Up to the front, it holds more than one identity of a pack at a time, each without
//! its photo encoder.
//!
//! Requests and answers are lines of JSON, each answer with its request's number `n`:
//!
//! - `{"n", "load": "<pack>", "identity"}`: loads it beside what is loaded: `{"n", "identity", "dim"}`;
//! - `{"n", "text", "identity"}`: `{"n", "identity", "vector"}`;
//! - `{"n", "drop": "<identity>"}`: lets it go: `{"n", "dropped"}`;
//! - a request that fails: `{"n", "error"}`.
//!
//! A text is in none of its messages: not in an error, nor in what a panic prints ([`say_no_texts`]).

use crate::{MAX_REQUEST_LINE, family, pack, send, speed};
use serde::Deserialize;
use std::io::{BufRead, Read};
use std::path::Path;

#[derive(Deserialize)]
struct Request {
    n: u64,
    load: Option<String>,
    text: Option<String>,
    drop: Option<String>,
    identity: Option<String>,
}

struct Loaded {
    identity: String,
    dim: usize,
    model: Box<dyn family::Family>,
}

/// Keeps texts out of what a failing program leaves behind: a panic's message may quote the string
/// it failed on, so only its place is printed, and no core file is written.
pub fn say_no_texts() {
    std::panic::set_hook(Box::new(|panic| {
        let at = panic
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        eprintln!("fotela-search: stopped by a fault at {at}");
    }));
    if let Err(e) = no_core() {
        eprintln!("fotela-search: core files cannot be turned off: {e}");
    }
}

/// No core file, and on Linux no memory handed to a program that collects them (`core_pattern` with
/// a pipe), which the kernel does not hold to the size limit.
fn no_core() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use rustix::process::{Resource, Rlimit, setrlimit};
        let none = Rlimit {
            current: Some(0),
            maximum: Some(0),
        };
        setrlimit(Resource::Core, none)?;
    }
    #[cfg(target_os = "linux")]
    {
        use rustix::process::{DumpableBehavior, set_dumpable_behavior};
        set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    }
    Ok(())
}

pub fn serve(models: &Path) -> Result<(), String> {
    say_no_texts();
    // One thread a text: four take twice the processor time to save 26 ms.
    speed::set_threads(1)?;
    let mut loaded: Vec<Loaded> = Vec::new();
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
        // What serde says may quote the text.
        let request: Request = serde_json::from_slice(&line).map_err(|_| "a request is not one this program reads")?;
        let mut answer = answer(models, &mut loaded, &request).unwrap_or_else(|e| serde_json::json!({ "error": e }));
        answer["n"] = request.n.into();
        send(&mut out, &answer)?;
    }
}

fn answer(models: &Path, loaded: &mut Vec<Loaded>, request: &Request) -> Result<serde_json::Value, String> {
    match (&request.load, &request.text, &request.drop, &request.identity) {
        (Some(id), None, None, Some(identity)) => {
            if !loaded.iter().any(|l| l.identity == *identity) {
                let pack = pack::Pack::open_as(models, id, identity)?;
                loaded.push(Loaded {
                    identity: identity.clone(),
                    dim: pack.known.dim,
                    model: family::open(&pack, true)?,
                });
            }
            let dim = loaded.iter().find(|l| l.identity == *identity).map(|l| l.dim);
            Ok(serde_json::json!({ "identity": identity, "dim": dim }))
        }
        (None, Some(text), None, Some(identity)) => {
            let l = loaded
                .iter_mut()
                .find(|l| l.identity == *identity)
                .ok_or_else(|| format!("{identity} is not loaded"))?;
            // Why is not said: a library's message may quote the text.
            let vector = l.model.embed_text(text).map_err(|_| "the model failed on this text")?;
            Ok(serde_json::json!({ "identity": l.identity, "vector": vector }))
        }
        (None, None, Some(identity), None) => {
            let before = loaded.len();
            loaded.retain(|l| l.identity != *identity);
            Ok(serde_json::json!({ "dropped": loaded.len() < before }))
        }
        _ => Err("a request has one of load, text or drop".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "linux")]
    fn a_crash_leaves_no_core_and_hands_none_to_a_collector() {
        use rustix::process::{DumpableBehavior, Resource, dumpable_behavior, getrlimit};
        no_core().unwrap();
        assert_eq!(dumpable_behavior().unwrap(), DumpableBehavior::NotDumpable);
        assert_eq!(getrlimit(Resource::Core).current, Some(0));
    }

    /// Run again as a program of its own, as what a panic prints cannot be read from inside.
    #[test]
    fn a_fault_prints_its_place_and_not_the_text_it_failed_on() {
        const RUN: &str = "FOTELA_SEARCH_TEST_FAULT";
        if std::env::var_os(RUN).is_some() {
            say_no_texts();
            let text = String::from("marked wörds");
            let _ = &text[..9];
            return;
        }
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "texts::tests::a_fault_prints_its_place_and_not_the_text_it_failed_on",
                "--nocapture",
            ])
            .env(RUN, "1")
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&ran.stderr)
        );
        assert!(!ran.status.success() && said.contains("stopped by a fault at"), "{said}");
        assert!(!said.contains("marked"), "{said}");
    }

    #[test]
    fn a_request_is_one_of_three_and_says_what_is_not_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let ask = |request: serde_json::Value| {
            answer(dir.path(), &mut Vec::new(), &serde_json::from_value(request).unwrap()).unwrap_err()
        };
        let own = pack::Known::find("eg2").unwrap().identity();
        assert!(ask(serde_json::json!({ "n": 1, "load": "eg2", "identity": own })).contains("not installed"));
        assert!(ask(serde_json::json!({ "n": 1, "text": "marked", "identity": own })).contains("is not loaded"));
        assert!(ask(serde_json::json!({ "n": 1, "text": "marked" })).contains("one of load, text or drop"));
        assert!(ask(serde_json::json!({ "n": 1, "text": "a", "drop": "b" })).contains("one of"));
    }
}

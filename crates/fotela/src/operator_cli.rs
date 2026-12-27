//! `fotela operator`: asks the running server on its socket (`operator.rs`) and says the answer.

use crate::human_bytes;
use fotela_core::mover::Trouble;
use serde_json::Value;
use std::path::Path;

/// The answer to `question`, by its name in it. `Err`: a sentence for a person.
#[cfg(unix)]
pub(crate) fn ask(socket: &Path, question: &str) -> Result<Value, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::time::Duration;

    let shown = socket.display();
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
            format!("nothing answers at {shown}: is fotela serve running, started since [operator] was added?")
        }
        std::io::ErrorKind::PermissionDenied => {
            format!("{shown}: only the user fotela serve runs as, and root, may ask")
        }
        _ => format!("{shown}: {e}"),
    };
    let mut stream = std::os::unix::net::UnixStream::connect(socket).map_err(failed)?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).map_err(failed)?;
    let line = serde_json::json!({ "v": 1, "ask": question });
    stream.write_all(format!("{line}\n").as_bytes()).map_err(failed)?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).map_err(failed)?;
    let mut answer: Value = serde_json::from_str(&answer).map_err(|_| format!("{shown}: that is no answer of fotela's"))?;
    match answer["error"].as_str() {
        None => Ok(answer[question].take()),
        Some("bad_request") => Err("the server does not know this question: it may be another version of fotela".into()),
        Some("in_use") => Err(
            "no link was made: it is only for a server with one account that never had a password. A forgotten password is reset by an administrator on the page, or with fotela account password while the server is stopped"
                .into(),
        ),
        Some("outside_account") => Err(
            "no link was made: the account signs in with the sign-in service it is tied to and needs no password. fotela account password gives it one while the server is stopped, and unties it"
                .into(),
        ),
        Some("no_account") => Err(
            "no link was made: there is no administrator to make it for. Stop the server and make one with fotela account create <login> --admin --no-password"
                .into(),
        ),
        Some("bad_config") => Err(
            "nothing was changed: the server cannot read [operator] in its config.toml, or it is no longer there".into(),
        ),
        Some(_) => Err("the server could not find it out; its log says why".into()),
    }
}

#[cfg(not(unix))]
pub(crate) fn ask(_: &Path, _: &str) -> Result<Value, String> {
    Err("[operator] is for Linux and macOS only".into())
}

pub(crate) fn say_first_link(link: &Value) {
    println!("{}", link["path"].as_str().unwrap_or("?"));
    println!("Put the server's address before it and send it to the administrator with the login name of their account.");
    println!(
        "It sets their password, once, until {}. A link made before it no longer works.",
        link["ends"].as_str().unwrap_or("?")
    );
}

pub(crate) fn say_reload(now: &Value) {
    println!(
        "{}",
        match now["look_only"] == true {
            true => LOOK_ONLY,
            false => "changes are taken",
        }
    );
}

const LOOK_ONLY: &str = "look only: nothing in a library can be added, changed or deleted";

pub(crate) fn say_state(state: &Value) {
    let text = |value: &Value| value.as_str().unwrap_or("?").to_owned();
    println!(
        "fotela {}, running for {} minutes",
        text(&state["version"]),
        state["uptime_seconds"].as_u64().unwrap_or(0) / 60
    );
    if state["health"] != "ok" {
        println!("It cannot record changes: look at its log, then start fotela serve again");
    }
    if state["look_only"] == true {
        println!("{LOOK_ONLY}");
    }
    println!("photos take {}", human_bytes(state["photo_bytes"].as_u64().unwrap_or(0)));
    let originals = &state["originals"];
    if let Some(waiting) = originals["waiting"].as_u64().filter(|n| *n > 0) {
        let bytes = human_bytes(originals["waiting_bytes"].as_u64().unwrap_or(0));
        println!(
            "{waiting} originals ({bytes}) wait to be moved to the storage, the first since {}",
            text(&originals["oldest"])
        );
    }
    if let Some(trouble) = originals["trouble"].as_str().and_then(Trouble::named) {
        let since = originals["trouble_since"].as_str();
        let since = since.map(|time| format!(", since {time}")).unwrap_or_default();
        println!("the storage of the originals {}{since}", trouble.said());
        if originals["away"] == true {
            println!("photos and videos that are only there cannot be opened or downloaded meanwhile");
        }
    }
    if originals["late"] == true {
        println!("the storage of the originals does not keep up: until they are there, the server has the only copy");
    }
    if let Some(damaged) = originals["damaged"].as_u64().filter(|n| *n > 0) {
        println!("originals damaged both here and in the storage: {damaged}; a backup may have them whole");
    }
    let backup = &state["backup"];
    if backup["set_up"] == true {
        match backup["last_good"].as_str() {
            Some(time) => println!("the last complete backup is of {time}"),
            None => println!("no complete backup is known"),
        }
        if let Some(bytes) = backup["bytes"].as_u64() {
            println!("backups take {}", human_bytes(bytes));
        }
        if backup["last_try"]["result"]
            .as_str()
            .is_some_and(|result| result != "complete")
        {
            println!(
                "the last try, at {}, was {}",
                text(&backup["last_try"]["time"]),
                text(&backup["last_try"]["result"])
            );
        }
        if backup["running"] == true {
            println!("a backup is running");
        }
    } else {
        println!("no backup is set up");
    }
    if let Some(job) = state["last_failure"]["job"].as_str() {
        println!("the last job that failed: {job}, at {}", text(&state["last_failure"]["time"]));
    }
    let fixed: Vec<&str> = state["fixed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !fixed.is_empty() {
        println!("an administrator cannot change: {}", fixed.join(", "));
    }
}

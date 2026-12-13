//! `POST /api/admin/folder-dialog`: the system's own folder dialog, opened on the computer
//! fotela runs on, for the page's folder fields (a watched folder, the backup folder, an
//! external library's folder). A browser gives a page no path of the computer it runs on, so
//! `serve` opens the dialog and answers the path chosen. Only a request from that computer may
//! ask ([`crate::auth::From::ThisComputer`]): the dialog opens on its screen.
//!
//! On macOS the dialog is AppleScript's `choose folder`, run by `/usr/bin/osascript`, part of
//! the system. `FOTELA_FOLDER_DIALOG` names another program to run in its place, on any
//! system (the tests): it is given the prompt and, when there is one, the folder to start in;
//! it prints the folder chosen and exits 0, or exits otherwise with `(-128)` in what it writes
//! to its standard error when the person cancelled, as `osascript` does.
//!
//! It writes nothing. The path only fills a field: the route the page then sends checks it as
//! it checks a path typed.

use crate::serve::{App, Failure};
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Asks `choose folder` for a folder; the prompt is the first argument and the folder to start
/// in, if any, the second. Arguments, never text put into the script.
const SCRIPT: &str = r#"on run argv
    tell me to activate
    if (count of argv) > 1 then
        return POSIX path of (choose folder with prompt (item 1 of argv) default location (POSIX file (item 2 of argv)))
    end if
    return POSIX path of (choose folder with prompt (item 1 of argv))
end run"#;

/// Whether a dialog is open: one at a time, as a person has one screen.
#[derive(Default)]
pub(crate) struct Desk(AtomicBool);

/// The desk held while a dialog is open.
struct Open<'a>(&'a Desk);

impl Desk {
    fn open(&self) -> Option<Open<'_>> {
        (!self.0.swap(true, Ordering::AcqRel)).then_some(Open(self))
    }
}

impl Drop for Open<'_> {
    fn drop(&mut self) {
        self.0.0.store(false, Ordering::Release);
    }
}

/// The program that shows the dialog and its first arguments, if this system has one.
fn program() -> Option<(OsString, Vec<OsString>)> {
    if let Some(program) = std::env::var_os("FOTELA_FOLDER_DIALOG").filter(|p| !p.is_empty()) {
        return Some((program, Vec::new()));
    }
    cfg!(target_os = "macos").then(|| ("/usr/bin/osascript".into(), vec!["-e".into(), SCRIPT.into()]))
}

/// Whether this server can open a folder dialog: what `GET /api/admin/server` says to a page on
/// this computer, so that it shows its Choose buttons.
pub(crate) fn available() -> bool {
    program().is_some()
}

/// `POST /api/admin/folder-dialog` `{"prompt", "start"?}`: open the dialog with `prompt` above
/// it, in `start` when that is a folder, and answer `{"dir"}`, the folder chosen, or
/// `{"dir": null}` when the person cancelled. 404 on a system without one, 409 while another is
/// open. The dialog stays open until the person answers; if the request goes away first, the
/// dialog is closed.
pub(crate) async fn choose(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    let (prompt, start) = parse(&body).map_err(|message| Failure(StatusCode::BAD_REQUEST, message.into()))?;
    let Some((program, mut args)) = program() else {
        return Err(Failure(
            StatusCode::NOT_FOUND,
            "this computer has no folder dialog fotela can open; type the folder's path".into(),
        ));
    };
    let Some(_open) = app.folder_dialog.open() else {
        return Err(Failure(StatusCode::CONFLICT, "a folder dialog is open already".into()));
    };
    args.push(prompt.into());
    // `choose folder` fails (-1700) on a place that is not there; without one it starts in the last folder used.
    let start = match start {
        Some(start) => tokio::task::spawn_blocking(move || Path::new(&start).is_dir().then_some(start))
            .await
            .unwrap_or(None),
        None => None,
    };
    args.extend(start.map(OsString::from));
    let output = tokio::process::Command::new(&program)
        .args(&args)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| failed(&format!("{}: {e}", Path::new(&program).display())))?;
    let dir = chosen(output.status.success(), &output.stdout, &output.stderr)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(serde_json::json!({ "dir": dir }))).into_response())
}

fn parse(body: &[u8]) -> Result<(String, Option<String>), String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    crate::serve::only_keys(object, &["prompt", "start"])?;
    let prompt = match object.get("prompt") {
        Some(serde_json::Value::String(prompt)) if !prompt.trim().is_empty() => prompt.clone(),
        Some(serde_json::Value::String(_)) => return Err("\"prompt\" is empty".into()),
        Some(_) => return Err("\"prompt\" is not a string".into()),
        None => return Err("\"prompt\" is missing".into()),
    };
    let start = match object.get("start") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(start)) => Some(start.trim().to_owned()).filter(|s| !s.is_empty()),
        Some(_) => return Err("\"start\" is not a string".into()),
    };
    Ok((prompt, start))
}

/// What the program's end says: the folder, `None` when the person cancelled, or why it failed.
fn chosen(success: bool, stdout: &[u8], stderr: &[u8]) -> Result<Option<String>, Failure> {
    let said = String::from_utf8_lossy(stderr);
    if !success {
        return match said.contains("(-128)") {
            true => Ok(None),
            false => Err(failed(
                said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("it stopped"),
            )),
        };
    }
    let path = String::from_utf8(stdout.to_vec()).map_err(|_| failed("the folder's name is not UTF-8"))?;
    let path = path.trim_end_matches(['\n', '\r']);
    // `POSIX path of` a folder ends with a slash; the root is the slash.
    let path = match path.strip_suffix('/') {
        Some(rest) if !rest.is_empty() => rest,
        _ => path,
    };
    match path.is_empty() {
        true => Err(failed("it named no folder")),
        false => Ok(Some(path.to_owned())),
    }
}

fn failed(why: &str) -> Failure {
    Failure(
        StatusCode::INTERNAL_SERVER_ERROR,
        format!("the folder dialog could not be opened: {why}").into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_chosen_loses_its_last_slash_and_a_cancel_is_no_folder() {
        let ok = |out: &str| chosen(true, out.as_bytes(), b"").ok().flatten();
        assert_eq!(ok("/Users/someone/Pictures/\n").as_deref(), Some("/Users/someone/Pictures"));
        assert_eq!(
            ok("/Volumes/Photo Drive/2026/\n").as_deref(),
            Some("/Volumes/Photo Drive/2026")
        );
        assert_eq!(ok("/\n").as_deref(), Some("/"));
        assert!(chosen(true, b"\n", b"").is_err());
        assert_eq!(
            chosen(false, b"", b"0:207: execution error: User canceled. (-128)\n").ok(),
            Some(None)
        );
        assert!(chosen(false, b"", b"execution error: No user interaction allowed. (-1713)\n").is_err());
    }

    #[test]
    fn the_body_has_a_prompt_and_perhaps_where_to_start() {
        assert_eq!(parse(br#"{"prompt":"Choose"}"#), Ok(("Choose".into(), None)));
        assert_eq!(
            parse(br#"{"prompt":"Choose","start":" /tmp "}"#),
            Ok(("Choose".into(), Some("/tmp".into())))
        );
        assert_eq!(parse(br#"{"prompt":"Choose","start":""}"#), Ok(("Choose".into(), None)));
        assert_eq!(parse(br#"{"prompt":"Choose","start":null}"#), Ok(("Choose".into(), None)));
        assert!(parse(br#"{"prompt":" "}"#).is_err());
        assert!(parse(br#"{}"#).is_err());
        assert!(parse(br#"{"prompt":"Choose","path":"/"}"#).is_err());
    }

    #[test]
    fn one_dialog_is_open_at_a_time() {
        let desk = Desk::default();
        let open = desk.open();
        assert!(open.is_some());
        assert!(desk.open().is_none());
        drop(open);
        assert!(desk.open().is_some());
    }
}

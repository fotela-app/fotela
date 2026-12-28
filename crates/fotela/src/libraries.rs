//! The libraries as an administrator creates and scans them from the page
//! (OpenSpec `admin-console`, D2, D5 and D6; design §24).
//!
//! A library is created on the writer thread (`Writer::run_mut`) while the
//! job desk is held ([`Jobs::hold`](crate::console::Jobs::hold)), and made
//! known to everything that reads the library list in the same writer job
//! ([`App::add_library`]), so two libraries created at once cannot undo each
//! other. It is granted to nobody: administrators see every library. The
//! folder of an external library is looked at off the writer first
//! ([`ExternalFolder::check`]): a share that hangs holds up the request,
//! not every write, and the desk is not held meanwhile.
//!
//! A scan of an external library is a job of the desk
//! ([`ScanRun`](fotela_core::ScanRun)): the folder is listed and read off
//! the writer, and each part of what was found is recorded by a writer job
//! of its own, so writes are answered between two parts. Nothing the folder
//! does reaches the writer: a folder that goes away ends the job with a
//! message. A failure to write fotela's own sidecars, index or journal stops
//! the writer, as it does for every other write, and the next start's
//! recovery reads what was written.

use crate::auth::Identity;
use crate::console::{Kind, MAX_FINDINGS, Ticket};
use crate::interim::Peer;
use crate::login::{bad_request, password_again};
use crate::restore::refuse_copying_to;
use crate::serve::{App, Failure, fail_stop, only_keys};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::{Error, ExternalFolder, Fixable, ScanOptions, ScanReport, Writer};
use std::sync::Arc;

fn abandoned() -> Response {
    Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()).into_response()
}

/// What `POST /api/admin/libraries` asks. Nothing here looks at the file system.
struct Create {
    slug: String,
    name: Option<String>,
    external_root: Option<std::path::PathBuf>,
    password: Option<String>,
}

fn parse_create(body: &[u8]) -> Result<Create, String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    only_keys(object, &["slug", "name", "external_root", "password"])?;
    let text = |name: &str| match object.get(name) {
        Some(serde_json::Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("\"{name}\" is not a string")),
        None => Ok(None),
    };
    let slug = text("slug")?.ok_or("\"slug\" is missing")?;
    let external_root = text("external_root")?.map(std::path::PathBuf::from);
    if external_root.as_ref().is_some_and(|dir| !dir.is_absolute()) {
        return Err("\"external_root\" must be an absolute path".into());
    }
    Ok(Create {
        slug,
        name: text("name")?,
        external_root,
        password: text("password")?,
    })
}

/// `POST /api/admin/libraries` `{"slug", "name"?, "external_root"?, "password"?}`:
/// create a library, or, with `external_root`, an external library over that
/// folder, which needs the password: the server reads files outside the
/// data directory from then on. 201 and the library as recorded.
pub(crate) async fn create(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Create {
        slug,
        name,
        external_root,
        password,
    } = match parse_create(&body) {
        Ok(asked) => asked,
        Err(message) => return bad_request(message),
    };
    let folder = match external_root {
        None => None,
        Some(dir) => {
            if let Err(fixed) = app.refuse_fixed(Fixable::Folders) {
                return fixed.into_response();
            }
            let Some(password) = password else {
                return bad_request("\"password\" is missing".into());
            };
            let refused = "log in to create an external library";
            if let Some(refusal) = password_again(&app, &identity, &peer, &headers, password, refused).await {
                return refusal;
            }
            // The folder and what it must not overlap, looked at off the writer.
            let around = match crate::watched::around(&app).await {
                Ok(around) => around,
                Err(failure) => return failure.into_response(),
            };
            let checked = tokio::task::spawn_blocking(move || Ok((ExternalFolder::check(&dir)?, around())));
            match checked.await {
                Ok(Ok(found)) => Some(found),
                // About the folder the person named, whatever it is.
                Ok(Err(Error::Rejected(message))) => return bad_request(message),
                Ok(Err(e)) => return bad_request(e.to_string()),
                Err(_) => return abandoned(),
            }
        }
    };
    let hold = match app.jobs.hold() {
        Ok(hold) => hold,
        Err(running) => return Failure(StatusCode::CONFLICT, running.into()).into_response(),
    };
    // A blocking thread of its own: a client that goes away leaves no library
    // the writer made and the server does not know.
    let shared = app.clone();
    let made = tokio::task::spawn_blocking(move || {
        let _hold = hold;
        let app = shared.clone();
        shared.writer.run_mut(move |inst| {
            // Answered whatever happens, so that the writer goes on: what
            // went wrong is this request's.
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let doc = match &folder {
                    Some((folder, watched)) => {
                        refuse_copying_to(&app.backup, folder.path())?;
                        inst.create_external_library(&slug, name.as_deref(), folder, watched)?
                    }
                    None => inst.create_library(&slug, name.as_deref())?,
                };
                app.add_library(doc.clone(), inst.upload_desk());
                Ok(doc)
            }))
            .unwrap_or_else(|_| Err(Error::Environment("the library could not be created".into())));
            Ok(made)
        })
    })
    .await;
    match made {
        Ok(Ok(Ok(doc))) => (StatusCode::CREATED, [(header::CACHE_CONTROL, "no-store")], Json(doc)).into_response(),
        Ok(Ok(Err(Error::Rejected(message)))) => bad_request(message),
        Ok(Ok(Err(e @ Error::LookOnly))) => Failure::from(e).into_response(),
        Ok(Ok(Err(e))) => {
            app.log(&format!("error: {e}"), "error: a library could not be created");
            Failure(StatusCode::INTERNAL_SERVER_ERROR, e.to_string().into()).into_response()
        }
        // Only a writer that had stopped before.
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned(),
    }
}

/// `POST /api/admin/libraries/{slug}/scan` `{"full", "accept_empty"?}`: scan
/// an external library, as `fotela scan` does; `full` reads every file
/// again. 202: the job has begun, and `GET /api/admin/jobs` follows it.
pub(crate) async fn scan(State(app): State<Arc<App>>, Path(slug): Path<String>, body: Bytes) -> Response {
    let options = match parse_scan(&body) {
        Ok(options) => options,
        Err(message) => return bad_request(message),
    };
    let Some(library) = app.libraries.find(&slug) else {
        return bad_request(format!("no library {slug:?}"));
    };
    if library.external_root.is_none() {
        return bad_request(format!(
            "library {slug} is not an external library: its photos are imported, not scanned"
        ));
    }
    if app.writer.stopped() {
        return fail_stop(&app, &Error::Environment("the writer has stopped".into())).into_response();
    }
    let ticket = match app.jobs.begin(Kind::Scan, Some(slug.clone())) {
        Ok(ticket) => ticket,
        Err(running) => return Failure(StatusCode::CONFLICT, running.into()).into_response(),
    };
    // From here on, whatever the folder does is the job's, not the answer's.
    tokio::spawn(run(app.clone(), ticket, slug, options));
    (
        StatusCode::ACCEPTED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({})),
    )
        .into_response()
}

/// `{"full", "accept_empty"?}`: `accept_empty` goes on although the folder
/// holds no file at all, as `fotela scan --accept-empty` does.
fn parse_scan(body: &[u8]) -> Result<ScanOptions, String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    only_keys(object, &["full", "accept_empty"])?;
    let switch = |name: &str| match object.get(name) {
        Some(serde_json::Value::Bool(on)) => Ok(Some(*on)),
        Some(_) => Err(format!("\"{name}\" is not true or false")),
        None => Ok(None),
    };
    Ok(ScanOptions {
        full: switch("full")?.ok_or("\"full\" is missing")?,
        accept_empty: switch("accept_empty")?.unwrap_or(false),
        from_page: true,
    })
}

/// The scan job: holds the desk until it ends, and says how.
async fn run(app: Arc<App>, ticket: Ticket, slug: String, options: ScanOptions) {
    let id = app.log_name(&slug);
    match steps(&app.writer, &ticket, slug, options).await {
        Ok(report) => {
            let findings = (!report.failed.is_empty()).then(|| {
                let shown = &report.failed[..report.failed.len().min(MAX_FINDINGS)];
                serde_json::to_value(shown).expect("findings serialise")
            });
            ticket.end_with(report.failed.is_empty(), summary(&report), findings);
        }
        Err(message) => {
            app.log(
                &format!("error: scan: {message}"),
                &format!("error: scan: library {id} was not scanned to its end"),
            );
            ticket.end(false, message);
        }
    }
}

/// Off the async threads; `Err` only when the thread was lost.
async fn off<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| "the scan was abandoned".to_owned())
}

/// Every step of the scan: reading off the writer, each part recorded by a
/// writer job of its own. `Err`: what ended the scan, for a person.
async fn steps(writer: &Writer, ticket: &Ticket, slug: String, options: ScanOptions) -> Result<ScanReport, String> {
    let said = |e: Error| e.to_string();
    let w = writer.clone();
    // Reads, and writes nothing: whatever goes wrong is the job's, never the writer's.
    let mut run = off(move || w.run(move |inst| Ok(inst.scan_begin(&slug, options))))
        .await?
        .map_err(said)?
        .map_err(said)?;
    loop {
        let (back, read) = off(move || {
            let read = run.read();
            (run, read)
        })
        .await?;
        run = back;
        if let Err(offline) = read {
            // What was written is in the index: the marker goes.
            let w = writer.clone();
            off(move || w.run(move |inst| run.finish(inst))).await?.map_err(said)?;
            return Err(offline.to_string());
        }
        let w = writer.clone();
        let (back, more) = off(move || {
            w.run(move |inst| match run.step(inst) {
                // The run comes back, to be ended.
                Err(Error::LookOnly) => Ok((run, None)),
                more => Ok((run, Some(more?))),
            })
        })
        .await?
        .map_err(said)?;
        run = back;
        let Some(more) = more else {
            let w = writer.clone();
            off(move || w.run(move |inst| run.finish(inst))).await?.map_err(said)?;
            return Err(Error::LookOnly.to_string());
        };
        let (done, total) = run.progress();
        ticket.progress(done, total);
        if !more {
            break;
        }
    }
    let w = writer.clone();
    off(move || w.run(move |inst| run.finish(inst))).await?.map_err(said)
}

/// How a scan ended, in the words `fotela scan` prints.
fn summary(r: &ScanReport) -> String {
    let mut said = vec![format!(
        "{} files scanned ({} read): {} new assets, {} already in the library",
        r.scanned, r.hashed, r.assets, r.duplicates
    )];
    if r.moved > 0 {
        said.push(format!("{} moved or renamed", r.moved));
    }
    if r.missing > 0 {
        said.push(format!(
            "{} assets lost their file and are now tagged \"original missing\"",
            r.missing
        ));
    }
    if r.found > 0 {
        said.push(format!("{} assets have their file back", r.found));
    }
    if !r.failed.is_empty() {
        said.push(format!("{} could not be read", r.failed.len()));
    }
    said.join("; ")
}

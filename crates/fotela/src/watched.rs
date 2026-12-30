//! The watched folders as an administrator sees and changes them from the
//! page (OpenSpec `admin-console`, D2 and D4; design §26).
//!
//! `watch.json` is written only on the writer thread, through
//! `Instance::watch_add`, `watch_change` and `watch_remove`, which check what
//! `fotela watch add` and `remove` check; the watcher then reads it again
//! (`WatchHandle::reload`). A change holds the job desk for its whole length
//! ([`Jobs::hold`](crate::console::Jobs::hold)), so none is made while a job
//! runs. Nothing about a folder becomes an error of the writer: whatever goes
//! wrong is this request's answer, and the writer goes on.

use crate::auth::Identity;
use crate::interim::Peer;
use crate::login::{bad_request, needs_account, password_again};
use crate::restore::refuse_copying_to;
use crate::serve::{App, Failure, fail_stop, only_keys};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::watch::WatchFolder;
use fotela_core::watch::config::Named;
use fotela_core::{Error, Instance, Resolved};
use std::path::PathBuf;
use std::sync::Arc;

/// `GET /api/watch`: every folder, and, when something keeps the watcher
/// from following `watch.json`, what it is.
pub(crate) async fn status(State(app): State<Arc<App>>) -> Response {
    let mut body = serde_json::json!({ "folders": app.watch.status() });
    if let Some(problem) = app.watch.problem() {
        body["problem"] = problem.into();
    }
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// A folder as recorded, in the words of `GET /api/watch`: its library by slug.
#[derive(serde::Serialize)]
struct Folder {
    dir: String,
    library: String,
    delete_after_import: bool,
}

impl Folder {
    fn of(inst: &Instance, folder: WatchFolder) -> Folder {
        let library = (inst.libraries().iter())
            .find(|l| l.library_id == folder.library_id)
            .map(|l| l.slug.to_string())
            .unwrap_or_default();
        Folder {
            dir: folder.dir,
            library,
            delete_after_import: folder.delete_after_import,
        }
    }
}

/// What a body asks: only the keys `known`, `dir` an absolute path among
/// them. Nothing here looks at the file system.
struct Asked(serde_json::Map<String, serde_json::Value>);

impl Asked {
    fn parse(body: &[u8], known: &[&str]) -> Result<(Asked, PathBuf), String> {
        let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
        let serde_json::Value::Object(object) = value else {
            return Err("the body is not a JSON object".into());
        };
        only_keys(&object, known)?;
        let asked = Asked(object);
        let dir = PathBuf::from(asked.text("dir")?.ok_or("\"dir\" is missing")?);
        if !dir.is_absolute() {
            return Err("\"dir\" must be an absolute path".into());
        }
        Ok((asked, dir))
    }

    fn text(&self, name: &str) -> Result<Option<String>, String> {
        match self.0.get(name) {
            Some(serde_json::Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(format!("\"{name}\" is not a string")),
            None => Ok(None),
        }
    }

    fn switch(&self) -> Result<bool, String> {
        match self.0.get("delete_after_import") {
            Some(serde_json::Value::Bool(b)) => Ok(*b),
            Some(_) => Err("\"delete_after_import\" is not true or false".into()),
            None => Err("\"delete_after_import\" is missing".into()),
        }
    }

    fn password(&self) -> Result<String, String> {
        self.text("password")?.ok_or_else(|| "\"password\" is missing".into())
    }
}

/// Make one change to `watch.json` on the writer thread while holding the
/// job desk, then have the watcher read it again. Both happen on a blocking
/// thread of their own, so a client that goes away leaves no change without
/// its reload; the reload is sent after anything but a refusal, which alone
/// is known to have written nothing. The answer is the folder as recorded, or why not: 409 while a
/// job runs, 400 for what is wrong with the request, 500 for what went wrong
/// on the disk.
async fn commit(
    app: Arc<App>,
    change: impl FnOnce(&Instance) -> fotela_core::Result<WatchFolder> + Send + 'static,
) -> Result<Folder, Failure> {
    let hold = (app.jobs.hold()).map_err(|running| Failure(StatusCode::CONFLICT, running.into()))?;
    let shared = app.clone();
    let done = tokio::task::spawn_blocking(move || {
        let _hold = hold;
        let made = shared.writer.run(move |inst| {
            // Answered whatever happens, so that the writer goes on: a
            // folder's trouble is never the writer's.
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| change(inst)))
                .unwrap_or_else(|_| Err(Error::Environment("the change could not be made".into())));
            Ok(made.map(|folder| Folder::of(inst, folder)))
        });
        // Also after a failure past the write (`watch_remove` forgets the
        // rows after it): only a refusal has changed nothing. `false` once
        // the watcher has stopped; `GET /api/watch` says so.
        if !matches!(made, Ok(Err(Error::Rejected(_)))) {
            shared.watch.reload();
        }
        made
    })
    .await;
    match done {
        Ok(Ok(Ok(folder))) => Ok(folder),
        Ok(Ok(Err(Error::Rejected(message)))) => Err(Failure(StatusCode::BAD_REQUEST, message.into())),
        Ok(Ok(Err(e))) => {
            app.log(&format!("error: {e}"), "error: the watched folders could not be changed");
            Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, e.to_string().into()))
        }
        // Only a writer that had stopped before.
        Ok(Err(e)) => Err(fail_stop(&app, &e)),
        Err(_) => Err(abandoned()),
    }
}

fn abandoned() -> Failure {
    Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())
}

/// The watched folders as recorded now, read on the writer (the watcher may
/// not have read a folder just added yet); unreadable, `watch.json` is said
/// by the change itself.
pub(crate) async fn recorded(app: &Arc<App>) -> Result<Vec<WatchFolder>, Failure> {
    let w = app.writer.clone();
    match tokio::task::spawn_blocking(move || w.run(|inst| Ok(inst.watch_folders().unwrap_or_default()))).await {
        Ok(Ok(folders)) => Ok(folders),
        Ok(Err(e)) => Err(fail_stop(app, &e)),
        Err(_) => Err(abandoned()),
    }
}

/// What a watched folder or an external library must not overlap: the
/// external libraries' folders and the watched folders as recorded now, to be
/// resolved off the writer by calling what this answers. A folder recorded
/// after this is compared as recorded.
pub(crate) async fn around(app: &Arc<App>) -> Result<impl FnOnce() -> Resolved + Send + 'static, Failure> {
    let watched = recorded(app).await?;
    let libraries = app.libraries.now();
    Ok(move || Resolved::around(&libraries, &watched))
}

/// `dir` as [`Named::among`] has it, looked at off the writer when it is not
/// a recorded name: the writer never looks at a watched folder for a change,
/// and a folder on a share that hangs is found by its recorded name.
async fn among(app: &Arc<App>, dir: PathBuf) -> Result<Named, Failure> {
    let watched = recorded(app).await?;
    tokio::task::spawn_blocking(move || Named::among(&dir, &watched))
        .await
        .map_err(|_| abandoned())
}

fn answer(status: StatusCode, folder: &Folder) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(folder)).into_response()
}

/// `POST /api/admin/watch` `{"dir", "library", "delete_after_import", "password"?}`:
/// watch a folder. Who asks is checked first: the server reads files outside
/// the data directory from then on, so somebody must be logged in. With
/// `delete_after_import` it needs the password: files are removed from the
/// folder.
pub(crate) async fn add(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let known = ["dir", "library", "delete_after_import", "password"];
    let asked = Asked::parse(&body, &known).and_then(|(asked, dir)| {
        let library = asked.text("library")?.ok_or("\"library\" is missing")?;
        let delete_after_import = asked.switch()?;
        let password = delete_after_import.then(|| asked.password()).transpose()?;
        Ok((dir, library, delete_after_import, password))
    });
    let (dir, library, delete_after_import, password) = match asked {
        Ok(asked) => asked,
        Err(message) => return bad_request(message),
    };
    let refused = "log in to add a watched folder";
    if let Some(password) = password {
        if let Some(refusal) = password_again(&app, &identity, &peer, &headers, password, refused).await {
            return refusal;
        }
    } else if let Some(refusal) = needs_account(&app, &identity, refused) {
        return refusal;
    }
    // Looked at off the writer: a folder on a share that hangs holds up this
    // request, not the writer. `watch_add` says what was found.
    let around = match around(&app).await {
        Ok(around) => around,
        Err(failure) => return failure.into_response(),
    };
    let looked = tokio::task::spawn_blocking(move || (Named::look(&dir), around(), dir.canonicalize().ok()));
    let (named, around, real) = match looked.await {
        Ok(looked) => looked,
        Err(_) => return abandoned().into_response(),
    };
    let desk = app.backup.clone();
    match commit(app, move |inst| {
        if let Some(real) = &real {
            refuse_copying_to(&desk, real)?;
        }
        inst.watch_add(&named, &library, delete_after_import, &around)
    })
    .await
    {
        Ok(folder) => answer(StatusCode::CREATED, &folder),
        Err(refusal) => refusal.into_response(),
    }
}

/// `POST /api/admin/watch/change` `{"dir", "delete_after_import", "password"?}`:
/// turn a folder's delete switch on or off. Turning it on needs the password:
/// files are removed from the folder from then on.
pub(crate) async fn change(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let asked = Asked::parse(&body, &["dir", "delete_after_import", "password"])
        .and_then(|(asked, dir)| Ok((asked.switch()?, asked, dir)));
    let (delete_after_import, asked, dir) = match asked {
        Ok(asked) => asked,
        Err(message) => return bad_request(message),
    };
    if delete_after_import {
        let password = match asked.password() {
            Ok(password) => password,
            Err(message) => return bad_request(message),
        };
        let refused = "log in to have files deleted after import";
        if let Some(refusal) = password_again(&app, &identity, &peer, &headers, password, refused).await {
            return refusal;
        }
    }
    // Turning deletion on, the folder and what it must not overlap are
    // looked at, off the writer; turning it off looks at nothing it need not.
    let looked = if delete_after_import {
        let around = match around(&app).await {
            Ok(around) => around,
            Err(failure) => return failure.into_response(),
        };
        tokio::task::spawn_blocking(move || (Named::look(&dir), around()))
            .await
            .map_err(|_| abandoned())
    } else {
        among(&app, dir).await.map(|named| (named, Resolved::default()))
    };
    let (named, around) = match looked {
        Ok(looked) => looked,
        Err(failure) => return failure.into_response(),
    };
    match commit(app, move |inst| inst.watch_change(&named, delete_after_import, &around)).await {
        Ok(folder) => answer(StatusCode::OK, &folder),
        Err(refusal) => refusal.into_response(),
    }
}

/// `POST /api/admin/watch/remove` `{"dir"}`: stop watching a folder. No
/// password: it can only make the server do less. What was imported stays.
pub(crate) async fn remove(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let dir = match Asked::parse(&body, &["dir"]) {
        Ok((_, dir)) => dir,
        Err(message) => return bad_request(message),
    };
    let named = match among(&app, dir).await {
        Ok(named) => named,
        Err(failure) => return failure.into_response(),
    };
    match commit(app, move |inst| inst.watch_remove(&named)).await {
        Ok(_) => (StatusCode::NO_CONTENT, [(header::CACHE_CONTROL, "no-store")]).into_response(),
        Err(refusal) => refusal.into_response(),
    }
}

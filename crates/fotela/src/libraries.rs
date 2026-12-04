//! The libraries as an administrator creates them from the page (OpenSpec
//! `admin-console`, D2; design §24).
//!
//! A library is created on the writer thread (`Writer::run_mut`) while the
//! job desk is held ([`Jobs::hold`](crate::console::Jobs::hold)), and made
//! known to everything that reads the library list in the same writer job
//! ([`App::add_library`]), so two libraries created at once cannot undo each
//! other. It is granted to nobody: administrators see every library. The
//! folder of an external library is looked at off the writer first
//! ([`ExternalFolder::check`]): a share that hangs holds up the request,
//! not every write, and the desk is not held meanwhile.

use crate::auth::Identity;
use crate::interim::Peer;
use crate::login::{bad_request, password_again};
use crate::serve::{App, Failure, fail_stop, only_keys};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::{Error, ExternalFolder};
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
    ConnectInfo(Peer { addr: peer, .. }): ConnectInfo<Peer>,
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
            let Some(password) = password else {
                return bad_request("\"password\" is missing".into());
            };
            let refused = "log in to create an external library";
            if let Some(refusal) = password_again(&app, &identity, peer, &headers, password, refused).await {
                return refusal;
            }
            match tokio::task::spawn_blocking(move || ExternalFolder::check(&dir)).await {
                Ok(Ok(folder)) => Some(folder),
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
                    Some(folder) => inst.create_external_library(&slug, name.as_deref(), folder)?,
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
        Ok(Ok(Err(e))) => {
            eprintln!("error: {e}");
            Failure(StatusCode::INTERNAL_SERVER_ERROR, e.to_string().into()).into_response()
        }
        // Only a writer that had stopped before.
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned(),
    }
}

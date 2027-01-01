//! Settling groups: what is kept and what goes to the trash.

use crate::auth::Identity;
use crate::serve::{App, Failure, Path, fail_stop};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::similar::KeepGroup;
use fotela_protocol::ids::is_ulid;
use serde::Deserialize;
use serde_json::json;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

/// The most groups one request may settle.
const MAX_GROUPS: usize = 200;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    groups: Vec<KeepGroup>,
}

fn parse(body: &[u8]) -> Result<Vec<KeepGroup>, String> {
    let request: Request = serde_json::from_slice(body).map_err(|e| format!("the body is not as asked: {e}"))?;
    if request.groups.is_empty() || request.groups.len() > MAX_GROUPS {
        return Err(format!("give 1 to {MAX_GROUPS} groups"));
    }
    for group in &request.groups {
        let mut ids = std::iter::once(&group.op_id).chain(&group.keep).chain(&group.trash);
        if let Some(id) = ids.find(|id| !is_ulid(id)) {
            return Err(format!("{id:?} is not a ULID"));
        }
    }
    Ok(request.groups)
}

/// `POST /api/v1/libraries/{slug}/similar/keep` `{"groups": [{"op_id", "keep", "trash", "merge", "decided"}]}`.
pub(crate) async fn keep(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(slug): Path<String>,
    body: Bytes,
) -> Result<Response, Failure> {
    let groups = parse(&body).map_err(|why| Failure(StatusCode::BAD_REQUEST, why.into()))?;
    let writer = app.writer.clone();
    let actor = identity.actor();
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            let kept = catch_unwind(AssertUnwindSafe(|| inst.similar_keep(&slug, groups, &actor)));
            match kept {
                Ok(kept) => kept.map(Some),
                Err(_) => Ok(None),
            }
        })
    })
    .await;
    app.faces.changed();
    app.similar.changed();
    match result {
        Ok(Ok(Some(groups))) => Ok(([(header::CACHE_CONTROL, "no-store")], Json(json!({ "groups": groups }))).into_response()),
        // What is a refusal is about the whole request. Anything else is the journal or the index
        // failing part way, and nothing more may be written.
        Ok(Err(e)) if e.is_refusal() => Err(e.into()),
        Ok(Err(e)) => Err(fail_stop(&app, &e)),
        Ok(Ok(None)) | Err(_) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    }
}

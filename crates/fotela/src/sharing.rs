//! Sharing a library, groups, leaving, and saying what is new (OpenSpec change `family-and-friends`).
//!
//! The guard has already decided who may call each route (`Owner` of the library, an
//! administrator, the one who is asking about themselves); these handlers check nothing of their
//! own. Every write goes through `Instance` inside one `Writer::run` closure, which replaces the
//! copy of the account document the guard reads before it returns, so a change takes effect on
//! the next request. A rule broken is a refusal, never an `Err`. No answer carries a login.

use crate::admin::{parse_object, string_of};
use crate::auth::Identity;
use crate::login::bad_request;
use crate::serve::{App, Failure, Path, fail_stop};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::sharing::{Grantee, ShareRefusal, access_view, group_views};
use fotela_core::{Error, Instance};
use fotela_protocol::{AccountId, AccountsDoc, GroupId, Level, Op};
use std::sync::Arc;

const ADMINISTRATOR_HAS_ALL: &str = "an administrator has every library";

fn abandoned() -> Failure {
    Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())
}

fn answer(body: serde_json::Value) -> Response {
    (StatusCode::OK, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// The status a refusal is answered with.
fn refused(r: &ShareRefusal) -> Failure {
    let status = match r {
        ShareRefusal::NoSuchLibrary(_) | ShareRefusal::NotShared => StatusCode::NOT_FOUND,
        ShareRefusal::OwnerLevel | ShareRefusal::IsOwner => StatusCode::FORBIDDEN,
        ShareRefusal::OwnerCannotLeave | ShareRefusal::GroupNameTaken => StatusCode::CONFLICT,
        ShareRefusal::BadName | ShareRefusal::NoSuchGroup | ShareRefusal::NoSuchAccount | ShareRefusal::AccountNotUsable => {
            StatusCode::BAD_REQUEST
        }
    };
    Failure(status, r.to_string().into())
}

/// Run `job` on the writer thread; when it changed the document, the copy the guard reads is
/// replaced in the same closure. Answers what the job gave back, or the response to send instead.
async fn write<T: Send + 'static>(
    app: &Arc<App>,
    job: impl FnOnce(&Instance) -> fotela_core::Result<Result<(AccountsDoc, T), ShareRefusal>> + Send + 'static,
) -> Result<T, Failure> {
    let writer = app.writer.clone();
    let shared = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            Ok(job(inst)?.map(|(doc, given)| {
                shared.auth.replace(doc);
                given
            }))
        })
    })
    .await;
    match result {
        Ok(Ok(Ok(given))) => Ok(given),
        Ok(Ok(Err(r))) => Err(refused(&r)),
        Ok(Err(Error::Rejected(message))) => Err(Failure(StatusCode::BAD_REQUEST, message.into())),
        Ok(Err(e)) => Err(fail_stop(app, &e)),
        Err(_) => Err(abandoned()),
    }
}

/// The account that is asking, or the 400 for those who have every library already.
fn asking(identity: &Identity) -> Result<AccountId, Failure> {
    match identity {
        Identity::Account(account) if !identity.is_administrator() => Ok(account.account_id.clone()),
        _ => Err(Failure(StatusCode::BAD_REQUEST, ADMINISTRATOR_HAS_ALL.into())),
    }
}

fn library_of(app: &App, slug: &str) -> Option<fotela_protocol::LibraryId> {
    app.auth.library(slug).map(|l| l.library_id)
}

/// `GET /api/v1/libraries/{slug}/access`: who has access to the library by a grant of its own.
pub(crate) async fn access(State(app): State<Arc<App>>, Path(slug): Path<String>) -> Response {
    let Some(library) = library_of(&app, &slug) else {
        return refused(&ShareRefusal::NoSuchLibrary(slug)).into_response();
    };
    answer(serde_json::to_value(access_view(&app.auth.accounts(), &library)).expect("a view serialises"))
}

/// `POST /api/v1/libraries/{slug}/access` `{"account_id" | "group_id", "level"}`: give `reader` or
/// `writer` to an account or a group, or with `null` take it away.
pub(crate) async fn share(State(app): State<Arc<App>>, Path(slug): Path<String>, body: Bytes) -> Response {
    let parsed = (|| {
        let object = parse_object(&body, &["account_id", "group_id", "level"])?;
        let grantee = match (object.get("account_id"), object.get("group_id")) {
            (Some(a), None) => {
                let id = string_of(a, "account_id")?;
                // An id that is none is an account that does not exist.
                Grantee::Account(AccountId::parse(&id).map_err(|_| "there is no such account".to_owned())?)
            }
            (None, Some(g)) => {
                let id = string_of(g, "group_id")?;
                Grantee::Group(GroupId::parse(&id).map_err(|_| "there is no such group".to_owned())?)
            }
            _ => return Err("name exactly one of \"account_id\" and \"group_id\"".to_owned()),
        };
        let level = match object.get("level") {
            Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(s)) if s == "reader" => Some(Level::Reader),
            Some(serde_json::Value::String(s)) if s == "writer" => Some(Level::Writer),
            Some(serde_json::Value::String(s)) if s == "owner" => Some(Level::Owner),
            Some(_) => return Err("\"level\" is not \"reader\", \"writer\" or null".to_owned()),
            None => return Err("\"level\" is missing".to_owned()),
        };
        Ok::<_, String>((grantee, level))
    })();
    let (grantee, level) = match parsed {
        Ok(parsed) => parsed,
        Err(message) => return bad_request(message),
    };
    let at = slug.clone();
    if let Err(failure) = write(&app, move |inst| {
        Ok(inst.library_share(&at, grantee, level)?.map(|doc| (doc, ())))
    })
    .await
    {
        return failure.into_response();
    }
    match library_of(&app, &slug) {
        Some(library) => answer(serde_json::to_value(access_view(&app.auth.accounts(), &library)).expect("a view serialises")),
        None => abandoned().into_response(),
    }
}

/// `POST /api/v1/libraries/{slug}/leave` `{}`: the one who asks stops being given the library.
pub(crate) async fn leave_library(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(slug): Path<String>,
    body: Bytes,
) -> Response {
    if let Err(message) = parse_object(&body, &[]) {
        return bad_request(message);
    }
    let account = match asking(&identity) {
        Ok(account) => account,
        Err(failure) => return failure.into_response(),
    };
    match write(&app, move |inst| {
        Ok(inst.library_leave(&slug, &account)?.map(|doc| (doc, ())))
    })
    .await
    {
        Ok(()) => answer(serde_json::json!({})),
        Err(failure) => failure.into_response(),
    }
}

/// `POST /api/v1/albums/{album_id}/leave` `{}`: the one who asks stops being shown the album.
/// Only this route sends `album.leave`, and always naming the one who asks.
pub(crate) async fn leave_album(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(album_id): Path<String>,
    body: Bytes,
) -> Result<Response, Failure> {
    if let Err(message) = parse_object(&body, &[]) {
        return Ok(bad_request(message));
    }
    let account = match asking(&identity) {
        Ok(account) => account,
        Err(failure) => return Err(failure),
    };
    let not_found = || Failure(StatusCode::NOT_FOUND, "not found".into());
    let at = album_id.clone();
    let library = crate::serve::blocking(&app, move |v| v.album_library(&at))
        .await?
        .ok_or_else(not_found)?;
    let slug = app
        .auth
        .libraries()
        .iter()
        .find(|l| l.library_id == library)
        .map(|l| l.slug.to_string())
        .ok_or_else(not_found)?;
    let op = Op::AlbumLeave {
        album_id,
        account_id: account.to_string(),
    };
    let writer = app.writer.clone();
    let actor = identity.actor();
    let result = tokio::task::spawn_blocking(move || writer.submit(&slug, op, None, &actor)).await;
    match result {
        Ok(Ok(_)) => Ok(answer(serde_json::json!({}))),
        Ok(Err(Error::Rejected(message))) => Err(Failure(StatusCode::BAD_REQUEST, message.into())),
        Ok(Err(e)) => Err(fail_stop(&app, &e)),
        Err(_) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    }
}

/// `GET /api/v1/groups`: every group with its members' names, never a login.
pub(crate) async fn groups(State(app): State<Arc<App>>) -> Response {
    answer(serde_json::json!({ "groups": group_views(&app.auth.accounts()) }))
}

fn members_of(value: &serde_json::Value) -> Result<Vec<AccountId>, String> {
    let list = value.as_array().ok_or("\"members\" is not a list of account ids")?;
    list.iter()
        .map(|v| {
            v.as_str()
                .and_then(|s| AccountId::parse(s).ok())
                .ok_or_else(|| "\"members\" is not a list of account ids".to_owned())
        })
        .collect()
}

/// `{"name"?, "members"?}`; a group is made with both.
fn parse_group(body: &[u8]) -> Result<(Option<String>, Option<Vec<AccountId>>), String> {
    let object = parse_object(body, &["name", "members"])?;
    let name = object.get("name").map(|v| string_of(v, "name")).transpose()?;
    let members = object.get("members").map(members_of).transpose()?;
    Ok((name, members))
}

fn group_answer(app: &App, id: &GroupId) -> Response {
    match group_views(&app.auth.accounts())
        .into_iter()
        .find(|g| g.group_id == id.as_str())
    {
        Some(view) => answer(serde_json::json!({ "group": view })),
        None => abandoned().into_response(),
    }
}

/// `POST /api/admin/groups` `{"name", "members"}`: a new group.
pub(crate) async fn group_create(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let (name, members) = match parse_group(&body) {
        Ok((Some(name), Some(members))) => (name, members),
        Ok(_) => return bad_request("\"name\" and \"members\" are both needed".into()),
        Err(message) => return bad_request(message),
    };
    match write(&app, move |inst| inst.group_create(name, members)).await {
        Ok(id) => group_answer(&app, &id),
        Err(failure) => failure.into_response(),
    }
}

/// `POST /api/admin/groups/{group_id}` `{"name"?, "members"?}`: rename a group or replace its members.
pub(crate) async fn group_change(State(app): State<Arc<App>>, Path(group_id): Path<String>, body: Bytes) -> Response {
    let Ok(id) = GroupId::parse(&group_id) else {
        return refused(&ShareRefusal::NoSuchGroup).into_response();
    };
    let (name, members) = match parse_group(&body) {
        Ok(parsed) => parsed,
        Err(message) => return bad_request(message),
    };
    let target = id.clone();
    match write(&app, move |inst| {
        Ok(inst.group_change(&target, name, members)?.map(|doc| (doc, ())))
    })
    .await
    {
        Ok(()) => group_answer(&app, &id),
        Err(failure) => failure.into_response(),
    }
}

/// `POST /api/admin/groups/{group_id}/remove` `{}`: take a group away, with what it was given.
pub(crate) async fn group_remove(State(app): State<Arc<App>>, Path(group_id): Path<String>, body: Bytes) -> Response {
    let Ok(id) = GroupId::parse(&group_id) else {
        return refused(&ShareRefusal::NoSuchGroup).into_response();
    };
    if let Err(message) = parse_object(&body, &[]) {
        return bad_request(message);
    }
    match write(&app, move |inst| Ok(inst.group_remove(&id)?.map(|doc| (doc, ())))).await {
        Ok(()) => answer(serde_json::json!({})),
        Err(failure) => failure.into_response(),
    }
}

/// `POST /api/v1/shared/seen` `{}`: the one who asks has looked at what is shared with them.
pub(crate) async fn seen(State(app): State<Arc<App>>, Extension(identity): Extension<Identity>, body: Bytes) -> Response {
    if let Err(message) = parse_object(&body, &[]) {
        return bad_request(message);
    }
    let Identity::Account(account) = &identity else {
        return bad_request("log in to say what you have seen".into());
    };
    let id = account.account_id.clone();
    match write(&app, move |inst| Ok(inst.shared_seen(&id)?.map(|doc| (doc, ())))).await {
        Ok(()) => answer(serde_json::json!({})),
        Err(failure) => failure.into_response(),
    }
}

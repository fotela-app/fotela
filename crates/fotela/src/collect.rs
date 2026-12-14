//! A writer's collect-link routes on an album: make, read again, change and remove the link, read
//! the waiting list, let a waiting file in or leave it out (OpenSpec change `family-and-friends`).
//!
//! The guard has already decided that the caller writes the album's library; these handlers check
//! nothing of their own about who asks. The link's state is the journal's (`album.collect`,
//! `album.collect_remove`); only its token is in `links.json`, put there before the record that
//! makes the link and erased after the record that removes it, both inside one `Writer::run`
//! closure. A token is answered only by making the link and by reading it again, with
//! `Cache-Control: no-store`, and is never in a path, a query, a log or the journal. A rule broken
//! is a refusal inside `Ok`, never an `Err`: that would stop the writer for good.

use crate::admin::parse_object;
use crate::auth::{Identity, now};
use crate::serve::{App, Failure, Path, blocking, fail_stop};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::links::new_link_token;
use fotela_core::{CollectRow, Error, GroupItem, MAX_BATCH, Viewer};
use fotela_protocol::links::COLLECT;
use fotela_protocol::{LinkId, Op, Timestamp};
use std::sync::Arc;

/// What a collect link's token starts with.
const COLLECT_PREFIX: &str = "fc1_";
/// How long a link works when its maker states no end: thirty days.
const DEFAULT_LIFE_S: i64 = 30 * 86_400;

fn bad(message: impl Into<String>) -> Failure {
    Failure(StatusCode::BAD_REQUEST, message.into().into())
}

fn not_found() -> Failure {
    Failure(StatusCode::NOT_FOUND, "not found".into())
}

fn abandoned() -> Failure {
    Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())
}

fn answer(status: StatusCode, body: serde_json::Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// What a writer closure gave back, as the response to send instead when it was refused.
fn settled<T>(app: &App, result: Result<fotela_core::Result<Result<T, Failure>>, tokio::task::JoinError>) -> Result<T, Failure> {
    match result {
        Ok(Ok(Ok(given))) => Ok(given),
        Ok(Ok(Err(failure))) => Err(failure),
        Ok(Err(Error::Rejected(message))) => Err(bad(message)),
        Ok(Err(e)) => Err(fail_stop(app, &e)),
        Err(_) => Err(abandoned()),
    }
}

/// The slug of the library an album is in.
async fn slug_of(app: &Arc<App>, album_id: &str) -> Result<String, Failure> {
    let at = album_id.to_owned();
    let library = blocking(app, move |v| v.album_library(&at)).await?.ok_or_else(not_found)?;
    app.auth
        .libraries()
        .iter()
        .find(|l| l.library_id == library)
        .map(|l| l.slug.to_string())
        .ok_or_else(not_found)
}

/// The link as a writer sees it: never the token.
fn view_of(v: &Viewer, row: &CollectRow) -> fotela_core::Result<serde_json::Value> {
    let (files, _) = v.collect_usage(&row.link_id)?;
    // A link that never ends has no `ends`: an answer never says `null`.
    let mut view = serde_json::json!({
        "link_id": row.link_id,
        "album_id": row.album_id,
        "on": row.on,
        "review": row.review,
        "guests_see": row.guests_see,
        "changed": row.changed_at,
        "files": files,
    });
    if let Some(ends) = &row.ends {
        view["ends"] = serde_json::json!(ends);
    }
    Ok(view)
}

/// `null` (never), or a time as the journal writes it (`2027-01-31T00:00:00Z`).
fn time_of(value: &serde_json::Value) -> Result<Option<Timestamp>, String> {
    match value {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) => Timestamp::parse(s)
            .map(Some)
            .ok_or_else(|| "\"ends\" is not a time such as 2027-01-31T00:00:00Z".to_owned()),
        _ => Err("\"ends\" is not a time or null".to_owned()),
    }
}

fn flag(object: &serde_json::Map<String, serde_json::Value>, name: &str) -> Result<Option<bool>, String> {
    match object.get(name) {
        None => Ok(None),
        Some(serde_json::Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("\"{name}\" is not true or false")),
    }
}

/// `{"ends"?, "review"?, "guests_see"?}`.
fn parse_make(body: &[u8]) -> Result<(Option<Timestamp>, bool, bool), String> {
    let object = parse_object(body, &["ends", "review", "guests_see"])?;
    let at = now();
    let ends = match object.get("ends") {
        None => Some(Timestamp::from_unix_seconds(at.unix_seconds() + DEFAULT_LIFE_S)),
        Some(value) => time_of(value)?,
    };
    if ends.is_some_and(|end| end <= at) {
        return Err("an end must be in the future".to_owned());
    }
    Ok((
        ends,
        flag(&object, "review")?.unwrap_or(true),
        flag(&object, "guests_see")?.unwrap_or(false),
    ))
}

/// The album's link that is not removed, and the token `links.json` keeps for it.
fn token_of(app: &App, link_id: &str) -> Option<String> {
    app.links()
        .links
        .iter()
        .find(|l| l.kind == COLLECT && l.link_id.as_str() == link_id)
        .and_then(|l| l.token.clone())
}

/// `POST /api/v1/albums/{album_id}/collect` `{"ends"?, "review"?, "guests_see"?}`: a new link, and
/// its token, which the page makes an address of. An album has one link that is not removed.
pub(crate) async fn make(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(album_id): Path<String>,
    body: Bytes,
) -> Result<Response, Failure> {
    let (ends, review, guests_see) = parse_make(&body).map_err(bad)?;
    let slug = slug_of(&app, &album_id).await?;
    let token = new_link_token(COLLECT_PREFIX)?;
    let writer = app.writer.clone();
    let shared = app.clone();
    let actor = identity.actor();
    let (album, kept) = (album_id.clone(), token.clone());
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            if shared.viewer.album_collect_link(&album)?.is_some() {
                return Ok(Err(Failure(
                    StatusCode::CONFLICT,
                    "this album has a collect link already".into(),
                )));
            }
            let link_id = inst.new_link_id();
            shared.replace_links(inst.collect_token_put(&link_id, &album, kept)?);
            let op = Op::AlbumCollect {
                album_id: album,
                link_id: link_id.to_string(),
                ends,
                on: true,
                review,
                guests_see,
            };
            match inst.submit(&slug, op, None, &actor) {
                Ok(_) => Ok(Ok(link_id)),
                Err(Error::Rejected(message)) => {
                    shared.replace_links(inst.collect_token_erase(&link_id)?);
                    Ok(Err(bad(message)))
                }
                Err(e) => Err(e),
            }
        })
    })
    .await;
    let link_id = settled(&app, result)?;
    let view = blocking(&app, move |v| {
        v.collect_link(link_id.as_str())?.map(|row| view_of(v, &row)).transpose()
    })
    .await?
    .ok_or_else(abandoned)?;
    let mut body = serde_json::json!({ "link": view, "token": token });
    if let Some(origin) = app.share_origin() {
        body["share_origin"] = origin.into();
    }
    Ok(answer(StatusCode::CREATED, body))
}

/// `GET /api/v1/albums/{album_id}/collect`: the link and its token, while it is not removed.
pub(crate) async fn read(State(app): State<Arc<App>>, Path(album_id): Path<String>) -> Result<Response, Failure> {
    let row = blocking(&app, move |v| v.album_collect_link(&album_id))
        .await?
        .ok_or_else(not_found)?;
    let token = token_of(&app, &row.link_id);
    let view = blocking(&app, move |v| view_of(v, &row)).await?;
    let mut body = serde_json::json!({ "link": view });
    if let Some(token) = token {
        body["token"] = token.into();
    }
    if let Some(origin) = app.share_origin() {
        body["share_origin"] = origin.into();
    }
    Ok(answer(StatusCode::OK, body))
}

/// `POST /api/v1/albums/{album_id}/collect/{link_id}` `{"ends"?, "on"?, "review"?, "guests_see"?}`:
/// what is given replaces what was; the record always holds the whole new state.
pub(crate) async fn change(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path((album_id, link_id)): Path<(String, String)>,
    body: Bytes,
) -> Result<Response, Failure> {
    let object = parse_object(&body, &["ends", "on", "review", "guests_see"]).map_err(bad)?;
    let ends = object.get("ends").map(time_of).transpose().map_err(bad)?;
    let (on, review, guests_see) = (
        flag(&object, "on").map_err(bad)?,
        flag(&object, "review").map_err(bad)?,
        flag(&object, "guests_see").map_err(bad)?,
    );
    let slug = slug_of(&app, &album_id).await?;
    let writer = app.writer.clone();
    let shared = app.clone();
    let actor = identity.actor();
    let (album, link) = (album_id, link_id.clone());
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            let Some(row) = shared.viewer.collect_link(&link)? else {
                return Ok(Err(not_found()));
            };
            if row.removed || row.album_id != album {
                return Ok(Err(not_found()));
            }
            let op = Op::AlbumCollect {
                album_id: album,
                link_id: link.clone(),
                ends: match ends {
                    Some(given) => given,
                    None => row.ends.as_deref().and_then(Timestamp::parse),
                },
                on: on.unwrap_or(row.on),
                review: review.unwrap_or(row.review),
                guests_see: guests_see.unwrap_or(row.guests_see),
            };
            match inst.submit(&slug, op, None, &actor) {
                Ok(_) => Ok(Ok(())),
                Err(Error::Rejected(message)) => Ok(Err(bad(message))),
                Err(e) => Err(e),
            }
        })
    })
    .await;
    settled(&app, result)?;
    let view = blocking(&app, move |v| {
        v.collect_link(&link_id)?.map(|row| view_of(v, &row)).transpose()
    })
    .await?
    .ok_or_else(abandoned)?;
    Ok(answer(StatusCode::OK, serde_json::json!({ "link": view })))
}

/// `POST /api/v1/albums/{album_id}/collect/{link_id}/remove` `{}`: the link never works again;
/// the record is written first and the token forgotten after it.
pub(crate) async fn remove(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path((album_id, link_id)): Path<(String, String)>,
    body: Bytes,
) -> Result<Response, Failure> {
    parse_object(&body, &[]).map_err(bad)?;
    let id = LinkId::parse(&link_id).map_err(|_| not_found())?;
    let slug = slug_of(&app, &album_id).await?;
    let writer = app.writer.clone();
    let shared = app.clone();
    let actor = identity.actor();
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            let Some(row) = shared.viewer.collect_link(id.as_str())? else {
                return Ok(Err(not_found()));
            };
            if row.removed || row.album_id != album_id {
                return Ok(Err(not_found()));
            }
            let op = Op::AlbumCollectRemove {
                album_id,
                link_id: id.to_string(),
            };
            match inst.submit(&slug, op, None, &actor) {
                Ok(_) => {}
                Err(Error::Rejected(message)) => return Ok(Err(bad(message))),
                Err(e) => return Err(e),
            }
            shared.replace_links(inst.collect_token_erase(&id)?);
            Ok(Ok(()))
        })
    })
    .await;
    settled(&app, result)?;
    Ok(answer(StatusCode::OK, serde_json::json!({})))
}

/// `GET /api/v1/albums/{album_id}/waiting`: the guests' files that wait, oldest first.
pub(crate) async fn waiting(State(app): State<Arc<App>>, Path(album_id): Path<String>) -> Result<Response, Failure> {
    let listed = blocking(&app, move |v| {
        let Some(waiting) = v.waiting_in_album(&album_id)? else {
            return Ok(None);
        };
        let mut assets = Vec::with_capacity(waiting.len());
        for file in waiting {
            // What `/t/` will answer, so that the page's address for the picture is the right one.
            let version = Viewer::guest_version(&file).unwrap_or_default();
            assets.push(serde_json::json!({
                "id": file.asset_id,
                "version": version,
                "guest_name": file.guest_name,
                "added": file.imported_at,
            }));
        }
        Ok(Some(assets))
    })
    .await?
    .ok_or_else(not_found)?;
    Ok(answer(StatusCode::OK, serde_json::json!({ "assets": listed })))
}

/// `{"assets": [ids]}`, each once.
fn parse_assets(body: &[u8]) -> Result<Vec<String>, String> {
    let object = parse_object(body, &["assets"])?;
    let list = object
        .get("assets")
        .and_then(|v| v.as_array())
        .ok_or("\"assets\" is not a list of asset ids")?;
    let mut ids: Vec<String> = Vec::new();
    for value in list {
        let id = value.as_str().ok_or("\"assets\" is not a list of asset ids")?;
        if !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_owned());
        }
    }
    if ids.is_empty() {
        return Err("no assets given".to_owned());
    }
    if ids.len() > MAX_BATCH {
        return Err(format!("{} assets at once; at most {MAX_BATCH}", ids.len()));
    }
    Ok(ids)
}

/// Decide what to do with the named waiting files, in one group of records. Only files that wait
/// in this album's links are touched: any other id refuses the whole request.
async fn decide(app: Arc<App>, identity: Identity, album_id: String, body: Bytes, let_in: bool) -> Result<Response, Failure> {
    let ids = parse_assets(&body).map_err(bad)?;
    let slug = slug_of(&app, &album_id).await?;
    let writer = app.writer.clone();
    let shared = app.clone();
    let actor = identity.actor();
    let done = ids.clone();
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            let waiting = shared.viewer.waiting_in_album(&album_id)?.unwrap_or_default();
            if let Some(other) = ids.iter().find(|id| !waiting.iter().any(|w| &w.asset_id == *id)) {
                return Ok(Err(bad(format!("{other} is not waiting in this album"))));
            }
            let item = |op| GroupItem {
                op,
                op_id: None,
                actor: actor.clone(),
            };
            let items: Vec<GroupItem> = if let_in {
                ids.iter()
                    .map(|id| item(Op::AssetRelease { asset_id: id.clone() }))
                    .chain([item(Op::AlbumAdd {
                        album_id: album_id.clone(),
                        assets: ids.clone(),
                    })])
                    .collect()
            } else {
                vec![item(Op::AssetTrash { assets: ids.clone() })]
            };
            for outcome in inst.submit_group(&slug, items)? {
                if let Err(message) = outcome {
                    return Ok(Err(bad(message)));
                }
            }
            Ok(Ok(()))
        })
    })
    .await;
    settled(&app, result)?;
    Ok(answer(StatusCode::OK, serde_json::json!({ "assets": done })))
}

/// `POST /api/v1/albums/{album_id}/waiting/let-in` `{"assets": [ids]}`: the files are let in and
/// put in the album, as one group.
pub(crate) async fn let_in(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(album_id): Path<String>,
    body: Bytes,
) -> Result<Response, Failure> {
    decide(app, identity, album_id, body, true).await
}

/// `POST /api/v1/albums/{album_id}/waiting/leave-out` `{"assets": [ids]}`: the files go to the
/// trash; restoring one makes it wait again.
pub(crate) async fn leave_out(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(album_id): Path<String>,
    body: Bytes,
) -> Result<Response, Failure> {
    decide(app, identity, album_id, body, false).await
}

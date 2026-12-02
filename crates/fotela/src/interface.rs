//! What a client that does not ship with the server reads (design doc §31).
//!
//! Every answer is an object, what is unknown is left out (never `null`), and a page says `more`
//! and `next`. All of these only read, through the viewer. Who may ask is decided before they run, and an asset or
//! library that is not granted is a 404 by then.

use crate::auth::Identity;
use crate::login::shown;
use crate::serve::{App, Failure, blocking};
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::{Changes, Collection};
use fotela_protocol::Level;
use serde::Deserialize;
use std::sync::Arc;

/// `GET /api/v1/session`: who is asking, by session or by device token. No `account` when nobody is.
pub(crate) async fn session(State(app): State<Arc<App>>, identity: Option<Extension<Identity>>) -> Response {
    let mut body = serde_json::json!({
        "setup": app.auth.accounts().accounts.is_empty(),
        "no_login": app.auth.no_login(),
    });
    if let Some(Extension(Identity::Account(account))) = identity {
        body["account"] = shown(&account);
    }
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// `GET /api/v1/devices`: the devices of the person who asks, never their hashes.
pub(crate) async fn devices(State(app): State<Arc<App>>, Extension(identity): Extension<Identity>) -> Response {
    let mut devices = Vec::new();
    if let Identity::Account(account) = identity {
        for d in &app.auth.accounts().devices {
            if d.account_id != account.account_id {
                continue;
            }
            let mut device = serde_json::json!({
                "device_id": d.device_id.to_string(),
                "name": d.name,
                "created": d.created.to_string(),
            });
            if let Some(at) = app.auth.last_used(&d.device_id) {
                device["last_used"] = at.to_string().into();
            }
            devices.push(device);
        }
    }
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "devices": devices })),
    )
        .into_response()
}

/// `GET /api/v1/libraries`: the libraries the one who asks may read, and what they may do there.
pub(crate) async fn libraries(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
) -> Result<Response, Failure> {
    let mut libraries = Vec::new();
    for summary in blocking(&app, |v| v.libraries()).await? {
        let Some(doc) = app.auth.library(&summary.slug) else {
            continue;
        };
        let Some(level) = identity.level(&doc.library_id) else {
            continue;
        };
        // An external library takes no upload from anyone.
        let takes_uploads = matches!(app.uploads.library(&summary.slug), Ok(Some(_)));
        libraries.push(serde_json::json!({
            "library_id": doc.library_id.to_string(),
            "slug": summary.slug,
            "name": summary.name,
            "level": level,
            "uploads": takes_uploads && level >= Level::Writer,
            "dated": summary.dated,
            "undated": summary.undated,
            "trashed": summary.trashed,
        }));
    }
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "libraries": libraries })),
    )
        .into_response())
}

#[derive(Deserialize)]
pub(crate) struct TimelineQuery {
    #[serde(default)]
    undated: u8,
    after: Option<String>,
    limit: Option<u32>,
}

/// `GET /api/v1/libraries/{slug}/timeline?undated=&after=&limit=`: a page of a timeline.
pub(crate) async fn timeline(
    State(app): State<Arc<App>>,
    Path(slug): Path<String>,
    Query(q): Query<TimelineQuery>,
) -> Result<Response, Failure> {
    let page = blocking(&app, move |v| {
        v.timeline(&slug, q.undated != 0, q.after.as_deref(), q.limit.unwrap_or(200))
    })
    .await?;
    let mut body = serde_json::json!({ "items": page.items, "more": page.next.is_some() });
    if let Some(next) = page.next {
        body["next"] = next.into();
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

/// `GET /api/v1/libraries/{slug}/months`: the months of the dated timeline with their counts, newest first.
pub(crate) async fn months(State(app): State<Arc<App>>, Path(slug): Path<String>) -> Result<Response, Failure> {
    let months = blocking(&app, move |v| v.months(&slug)).await?;
    let months: Vec<_> = months
        .into_iter()
        .map(|m| serde_json::json!({ "month": m.month, "count": m.count }))
        .collect();
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "months": months })),
    )
        .into_response())
}

#[derive(Deserialize)]
pub(crate) struct MonthQuery {
    after: Option<String>,
    limit: Option<u32>,
}

/// `GET /api/v1/libraries/{slug}/months/{month}?after=&limit=`: a page of one month, newest first.
pub(crate) async fn month(
    State(app): State<Arc<App>>,
    Path((slug, month)): Path<(String, String)>,
    Query(q): Query<MonthQuery>,
) -> Result<Response, Failure> {
    let page = blocking(&app, move |v| {
        v.month(&slug, &month, q.after.as_deref(), q.limit.unwrap_or(200))
    })
    .await?;
    let mut body = serde_json::json!({ "items": page.items, "more": page.next.is_some() });
    if let Some(next) = page.next {
        body["next"] = next.into();
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

#[derive(Deserialize)]
pub(crate) struct CollectionQuery {
    album: Option<String>,
    tag: Option<String>,
    favorite: Option<String>,
    undated: Option<String>,
    after: Option<String>,
    limit: Option<u32>,
}

impl CollectionQuery {
    fn which(&self) -> Result<Collection, Failure> {
        let bad = |m: &str| Failure(StatusCode::BAD_REQUEST, m.into());
        let flag = |name: &str, v: &Option<String>| match v.as_deref() {
            None => Ok(false),
            Some("1") => Ok(true),
            Some(_) => Err(bad(&format!("{name} is 1 or left out"))),
        };
        let favorite = flag("favorite", &self.favorite)?;
        let undated = flag("undated", &self.undated)?;
        let given = [self.album.is_some(), self.tag.is_some(), favorite, undated];
        if given.iter().filter(|g| **g).count() != 1 {
            return Err(bad("give exactly one of album, tag, favorite=1, undated=1"));
        }
        Ok(if let Some(album) = &self.album {
            Collection::Album(album.clone())
        } else if let Some(tag) = &self.tag {
            Collection::Tag(tag.clone())
        } else if favorite {
            Collection::Favorite
        } else {
            Collection::Undated
        })
    }
}

/// `GET /api/v1/libraries/{slug}/assets?album=&tag=&favorite=&undated=&after=&limit=`: a page of one collection.
pub(crate) async fn collection(
    State(app): State<Arc<App>>,
    Path(slug): Path<String>,
    Query(q): Query<CollectionQuery>,
) -> Result<Response, Failure> {
    let which = q.which()?;
    let page = blocking(&app, move |v| {
        v.collection(&slug, &which, q.after.as_deref(), q.limit.unwrap_or(200))
    })
    .await?;
    let page = page.ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such album".into()))?;
    let mut body = serde_json::json!({ "items": page.items, "more": page.next.is_some() });
    if let Some(next) = page.next {
        body["next"] = next.into();
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

/// `GET /api/v1/libraries/{slug}/assets/ids?<the same filter>`: every id of one collection.
pub(crate) async fn collection_ids(
    State(app): State<Arc<App>>,
    Path(slug): Path<String>,
    Query(q): Query<CollectionQuery>,
) -> Result<Response, Failure> {
    let which = q.which()?;
    let ids = blocking(&app, move |v| v.collection_ids(&slug, &which)).await?;
    let ids = ids.ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such album".into()))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(serde_json::json!({ "ids": ids }))).into_response())
}

/// `GET /api/v1/libraries/{slug}/albums`: the albums with their counts and a cover.
pub(crate) async fn albums(State(app): State<Arc<App>>, Path(slug): Path<String>) -> Result<Response, Failure> {
    let albums = blocking(&app, move |v| v.albums(&slug)).await?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "albums": albums })),
    )
        .into_response())
}

/// `GET /api/v1/libraries/{slug}/tags`: the tags with their counts.
pub(crate) async fn tags(State(app): State<Arc<App>>, Path(slug): Path<String>) -> Result<Response, Failure> {
    let tags = blocking(&app, move |v| v.tags(&slug)).await?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "tags": tags })),
    )
        .into_response())
}

#[derive(Deserialize)]
pub(crate) struct TrashQuery {
    after: Option<String>,
    limit: Option<u32>,
}

/// `GET /api/v1/libraries/{slug}/trash?after=&limit=`: a page of the trash, most recently trashed first.
pub(crate) async fn trash(
    State(app): State<Arc<App>>,
    Path(slug): Path<String>,
    Query(q): Query<TrashQuery>,
) -> Result<Response, Failure> {
    let page = blocking(&app, move |v| v.trash(&slug, q.after.as_deref(), q.limit.unwrap_or(200))).await?;
    let mut body = serde_json::json!({ "items": page.items, "more": page.next.is_some() });
    if let Some(next) = page.next {
        body["next"] = next.into();
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

/// `GET /api/v1/assets/{asset_id}`: everything known about one asset.
pub(crate) async fn asset(State(app): State<Arc<App>>, Path(asset_id): Path<String>) -> Result<Response, Failure> {
    let detail = blocking(&app, move |v| v.asset(&asset_id)).await?;
    let detail = detail.ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such asset".into()))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(detail)).into_response())
}

#[derive(Deserialize)]
pub(crate) struct ChangesQuery {
    after: Option<String>,
    limit: Option<u32>,
}

/// `GET /api/v1/libraries/{slug}/changes?after=&limit=`: a page of what changed after a position.
pub(crate) async fn changes(
    State(app): State<Arc<App>>,
    Path(slug): Path<String>,
    Query(q): Query<ChangesQuery>,
) -> Result<Response, Failure> {
    let view = app.feed_view.clone();
    let found = blocking(&app, move |v| {
        v.changes(&slug, q.after.as_deref(), q.limit.unwrap_or(200), &view)
    })
    .await?;
    let no_store = [(header::CACHE_CONTROL, "no-store")];
    Ok(match found {
        Changes::Page(page) => (no_store, Json(page)).into_response(),
        Changes::StartOver => (
            StatusCode::GONE,
            no_store,
            Json(serde_json::json!({
                "error": "this position cannot be continued; read the library from the start",
                "start_over": true,
            })),
        )
            .into_response(),
    })
}

//! What a client that does not ship with the server reads (design doc §31).
//!
//! Every answer is an object, what is unknown is left out (never `null`), and a page says `more`
//! and `next`. All of these only read, through the viewer. Who may ask is decided before they run, and an asset or
//! library that is not granted is a 404 by then.

use crate::auth::{Access, Identity};
use crate::interim::Peer;
use crate::login::{confirmed_for, shown};
use crate::serve::{App, Failure, Path, Query, blocking};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::{AlbumSummary, Changes, Collection};
use fotela_protocol::AccountsDoc;
use fotela_protocol::Level;
use serde::Deserialize;
use std::sync::Arc;

/// `GET /api/v1/session`: who is asking, by session or by device token. No `account` when nobody is.
pub(crate) async fn session(
    State(app): State<Arc<App>>,
    identity: Option<Extension<Identity>>,
    ConnectInfo(Peer { local, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
) -> Response {
    let mut body = serde_json::json!({
        "setup": app.auth.accounts().accounts.is_empty(),
        "no_login": app.auth.no_login(),
    });
    if app.look_only.is_on() && identity.is_some() {
        body["look_only"] = true.into();
    }
    if app.mover.as_ref().is_some_and(|mover| mover.is_away()) && identity.is_some() {
        body["storage_away"] = true.into();
    }
    if let Some(outside) = &app.outside {
        body["sign_in"] = serde_json::json!({ "name": outside.service.name });
    }
    if let Some(Extension(Identity::Account(account))) = identity {
        body["account"] = shown(&account);
        if account.is_outside()
            && let Some(ms) = confirmed_for(&app, &headers, local.port())
        {
            body["confirmed_s"] = ms.div_ceil(1000).into();
        }
    }
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// `GET /api/v1/devices`: the devices of the person who asks, never their hashes.
pub(crate) async fn devices(State(app): State<Arc<App>>, Extension(identity): Extension<Identity>) -> Response {
    let devices = match identity {
        Identity::Account(account) => crate::devices::device_views(&app, &account.account_id),
        _ => Vec::new(),
    };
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
        let takes_uploads = matches!(app.uploads().library(&summary.slug), Ok(Some(_)));
        libraries.push(serde_json::json!({
            "library_id": doc.library_id.to_string(),
            "slug": summary.slug,
            "name": summary.name,
            "level": level,
            "uploads": takes_uploads && level >= Level::Writer,
            "dated": summary.dated,
            "undated": summary.undated,
            // The count of the trash this account is shown: a writer's lists guests' files
            // left out, a reader's does not.
            "trashed": if level >= Level::Writer { summary.trashed_with_waiting } else { summary.trashed },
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
    person: Option<String>,
    favorite: Option<String>,
    undated: Option<String>,
    /// `unsure`, of a person's photos: those fotela is least sure of first.
    order: Option<String>,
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
        let given = [
            self.album.is_some(),
            self.tag.is_some(),
            self.person.is_some(),
            favorite,
            undated,
        ];
        if given.iter().filter(|g| **g).count() != 1 {
            return Err(bad("give exactly one of album, tag, person, favorite=1, undated=1"));
        }
        match self.order.as_deref() {
            None => {}
            Some("unsure") if self.person.is_some() => {}
            Some(_) => return Err(bad("order is unsure, and only of a person's photos")),
        }
        Ok(if let Some(album) = &self.album {
            Collection::Album(album.clone())
        } else if let Some(tag) = &self.tag {
            Collection::Tag(tag.clone())
        } else if let Some(person) = &self.person {
            Collection::Person(person.clone())
        } else if favorite {
            Collection::Favorite
        } else {
            Collection::Undated
        })
    }
}

/// `GET /api/v1/libraries/{slug}/assets?album=&tag=&person=&favorite=&undated=&order=&after=&limit=`: a page of one collection.
/// A person's photos each say which faces on them are theirs.
pub(crate) async fn collection(
    State(app): State<Arc<App>>,
    Path(slug): Path<String>,
    Query(q): Query<CollectionQuery>,
) -> Result<Response, Failure> {
    let which = q.which()?;
    if let Collection::Person(person) = which {
        let page = blocking(&app, move |v| {
            v.person_photos(&slug, &person, q.order.is_some(), q.after.as_deref(), q.limit.unwrap_or(200))
        })
        .await?;
        let page = page.ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such album or person".into()))?;
        return Ok(a_page(
            serde_json::json!({ "items": page.items, "more": page.next.is_some() }),
            page.next,
        ));
    }
    let page = blocking(&app, move |v| {
        v.collection(&slug, &which, q.after.as_deref(), q.limit.unwrap_or(200))
    })
    .await?;
    let page = page.ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such album or person".into()))?;
    Ok(a_page(
        serde_json::json!({ "items": page.items, "more": page.next.is_some() }),
        page.next,
    ))
}

fn a_page(mut body: serde_json::Value, next: Option<String>) -> Response {
    if let Some(next) = next {
        body["next"] = next.into();
    }
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// `GET /api/v1/libraries/{slug}/assets/ids?<the same filter>`: every id of one collection.
pub(crate) async fn collection_ids(
    State(app): State<Arc<App>>,
    Path(slug): Path<String>,
    Query(q): Query<CollectionQuery>,
) -> Result<Response, Failure> {
    let which = q.which()?;
    if q.order.is_some() {
        return Err(Failure(StatusCode::BAD_REQUEST, "ids come in one order".into()));
    }
    let ids = blocking(&app, move |v| v.collection_ids(&slug, &which)).await?;
    let ids = ids.ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such album or person".into()))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(serde_json::json!({ "ids": ids }))).into_response())
}

/// The name an account id is shown by: the account's name, or the id when no account has it.
fn name_of(doc: &AccountsDoc, account_id: &str) -> String {
    doc.accounts
        .iter()
        .find(|a| a.account_id.as_str() == account_id)
        .map_or_else(|| account_id.to_owned(), |a| a.name.clone())
}

fn group_name_of(doc: &AccountsDoc, group_id: &str) -> String {
    doc.groups
        .iter()
        .find(|g| g.group_id.as_str() == group_id)
        .map_or_else(|| group_id.to_owned(), |g| g.name.clone())
}

/// Whether something became shown after the account last looked (`seen_shared`; never looked: new).
fn is_new(since: Option<&str>, seen: Option<fotela_protocol::Timestamp>) -> bool {
    let Some(seen) = seen else {
        return true;
    };
    match since {
        None => false,
        Some(since) => match fotela_protocol::Timestamp::parse(since) {
            Some(since) => since > seen,
            None => since > seen.to_string().as_str(),
        },
    }
}

/// A favourite belongs to the library's members: to an account an album is shown to, the cover and
/// the items of the album are never favourites (`false`, as in the asset's detail; the field stays,
/// so that the answer has the shape it always has).
fn without_favourite(value: &mut serde_json::Value) {
    if let Some(object) = value.as_object_mut()
        && object.contains_key("favorite")
    {
        object.insert("favorite".into(), false.into());
    }
}

/// An album as a member sees it: with whether it is shared, with whom, and who changed it last.
fn with_sharing(doc: &AccountsDoc, album: &AlbumSummary) -> serde_json::Value {
    let mut body = serde_json::to_value(album).expect("an album serialises");
    body["shared"] = album.shared.into();
    body["people"] = album
        .people
        .iter()
        .map(|id| serde_json::json!({ "account_id": id, "name": name_of(doc, id) }))
        .collect::<Vec<_>>()
        .into();
    body["groups"] = album
        .groups
        .iter()
        .map(|id| serde_json::json!({ "group_id": id, "name": group_name_of(doc, id) }))
        .collect::<Vec<_>>()
        .into();
    if let (Some(at), Some(by)) = (&album.changed_at, &album.changed_by) {
        let by = match by.strip_prefix("user:") {
            Some(id) => name_of(doc, id),
            None => by.clone(),
        };
        body["changed"] = serde_json::json!({ "by": by, "at": at });
    }
    body
}

/// `GET /api/v1/libraries/{slug}/albums`: the albums with their counts, a cover and their sharing.
pub(crate) async fn albums(State(app): State<Arc<App>>, Path(slug): Path<String>) -> Result<Response, Failure> {
    let albums = blocking(&app, move |v| v.albums(&slug)).await?;
    let doc = app.auth.accounts();
    let albums: Vec<_> = albums.iter().map(|a| with_sharing(&doc, a)).collect();
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "albums": albums })),
    )
        .into_response())
}

/// `GET /api/v1/shared`: the albums of any library shown to the one who asks, each with whether it
/// is `new` to them, and the libraries shared with them. An album's sharing is the members'
/// business and is left out.
pub(crate) async fn shared(State(app): State<Arc<App>>, Extension(identity): Extension<Identity>) -> Result<Response, Failure> {
    let doc = app.auth.accounts();
    let (shown, libraries) = match &identity {
        // An administrator reads every library already: nothing is shown to it from outside.
        Identity::Account(account) if !identity.is_administrator() => {
            let id = account.account_id.to_string();
            let groups = app.auth.groups_of(&account.account_id);
            let shown = blocking(&app, move |v| v.shown_albums_to(&id, &groups)).await?;
            let libraries = doc
                .accounts
                .iter()
                .find(|a| a.account_id == account.account_id)
                .map(|a| fotela_core::sharing::shared_libraries(&doc, a, &app.auth.libraries()))
                .unwrap_or_default();
            (shown, libraries)
        }
        _ => (Vec::new(), Vec::new()),
    };
    let seen = match &identity {
        Identity::Account(account) => doc
            .accounts
            .iter()
            .find(|a| a.account_id == account.account_id)
            .and_then(|a| a.seen_shared),
        Identity::Open => None,
    };
    let albums = shown
        .iter()
        .map(|a| {
            let mut body = serde_json::to_value(&a.album).expect("an album serialises");
            if let Some(cover) = body.get_mut("cover") {
                without_favourite(cover);
            }
            body["new"] = is_new(a.since.as_deref(), seen).into();
            body
        })
        .collect::<Vec<_>>();
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "albums": albums, "libraries": libraries })),
    )
        .into_response())
}

/// `GET /api/v1/albums/{album_id}`: one album; to a member with its sharing.
pub(crate) async fn album(
    State(app): State<Arc<App>>,
    Path(album_id): Path<String>,
    access: Option<Extension<Access>>,
) -> Result<Response, Failure> {
    let album = blocking(&app, move |v| v.album_by_id(&album_id)).await?;
    let album = album.ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such album".into()))?;
    let body = match access {
        Some(Extension(Access::Shown)) => {
            let mut body = serde_json::to_value(&album).expect("an album serialises");
            if let Some(cover) = body.get_mut("cover") {
                without_favourite(cover);
            }
            body
        }
        _ => with_sharing(&app.auth.accounts(), &album),
    };
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

/// `GET /api/v1/albums/{album_id}/assets?after=&limit=`: a page of one album, as `…/assets?album=` gives it.
pub(crate) async fn album_assets(
    State(app): State<Arc<App>>,
    Path(album_id): Path<String>,
    Query(q): Query<MonthQuery>,
    access: Option<Extension<Access>>,
) -> Result<Response, Failure> {
    let page = blocking(&app, move |v| {
        v.album_page(&album_id, q.after.as_deref(), q.limit.unwrap_or(200))
    })
    .await?;
    let page = page.ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such album".into()))?;
    let mut items = serde_json::to_value(&page.items).expect("items serialise");
    if matches!(access, Some(Extension(Access::Shown))) {
        for item in items.as_array_mut().into_iter().flatten() {
            without_favourite(item);
        }
    }
    let mut body = serde_json::json!({ "items": items, "more": page.next.is_some() });
    if let Some(next) = page.next {
        body["next"] = next.into();
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

/// `GET /api/v1/people`: who an album can be shown to: every enabled account but the one who asks,
/// by name. Names only: no login, role or grant.
pub(crate) async fn people(State(app): State<Arc<App>>, Extension(identity): Extension<Identity>) -> Response {
    let me = match &identity {
        Identity::Account(account) => Some(account.account_id.clone()),
        Identity::Open => None,
    };
    let doc = app.auth.accounts();
    let now = crate::auth::now();
    let mut people: Vec<_> = doc
        .accounts
        .iter()
        .filter(|a| fotela_core::accounts::usable(a, now) && Some(&a.account_id) != me.as_ref())
        .map(|a| (a.name.clone(), a.account_id.to_string()))
        .collect();
    people.sort();
    let people: Vec<_> = people
        .into_iter()
        .map(|(name, account_id)| serde_json::json!({ "account_id": account_id, "name": name }))
        .collect();
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "people": people })),
    )
        .into_response()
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
    identity: Option<Extension<Identity>>,
) -> Result<Response, Failure> {
    // A guest's file left out by a writer is the writers' to see and restore.
    let with_waiting = match (&identity, app.auth.library(&slug)) {
        (Some(Extension(who)), Some(lib)) => who.level(&lib.library_id) >= Some(fotela_protocol::Level::Writer),
        _ => false,
    };
    let page = blocking(&app, move |v| {
        v.trash(&slug, q.after.as_deref(), q.limit.unwrap_or(200), with_waiting)
    })
    .await?;
    let mut body = serde_json::json!({ "items": page.items, "more": page.next.is_some() });
    if let Some(next) = page.next {
        body["next"] = next.into();
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

/// `GET /api/v1/assets/{asset_id}`: everything known about one asset; through an album shown to
/// the one who asks, only that album and none of the library's tags and favourites.
pub(crate) async fn asset(
    State(app): State<Arc<App>>,
    Path(asset_id): Path<String>,
    access: Option<Extension<Access>>,
    identity: Option<Extension<Identity>>,
) -> Result<Response, Failure> {
    let through_album = matches!(access, Some(Extension(Access::Shown)));
    let detail = match (access, identity) {
        (Some(Extension(Access::Shown)), Some(Extension(Identity::Account(account)))) => {
            let account_id = account.account_id.to_string();
            let groups = app.auth.groups_of(&account.account_id);
            blocking(&app, move |v| v.asset_as_shown_to(&asset_id, &account_id, &groups)).await?
        }
        _ => blocking(&app, move |v| v.asset(&asset_id)).await?,
    };
    let detail = detail.ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such asset".into()))?;
    let mut body = serde_json::to_value(&detail).expect("a detail serialises");
    // Faces are the library's: never for an account the asset is only shown to.
    if !through_album {
        let asset_id = detail.id.clone();
        let faces_of = app.clone();
        if let Some(faces) = blocking(&app, move |v| crate::faces::of_asset(&faces_of, v, &asset_id)).await? {
            body["faces"] = faces;
        }
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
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
        Changes::StartOver => Failure(
            StatusCode::GONE,
            "this position cannot be continued; read the library from the start".into(),
        )
        .into_response(),
    })
}

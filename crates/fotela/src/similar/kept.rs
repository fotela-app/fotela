//! What was kept together, and clearing it.

use crate::auth::Identity;
use crate::serve::{App, Failure, Path, Query, fail_stop};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::similar::Distinct;
use fotela_core::{GroupItem, Instance, MAX_BATCH, Writer};
use fotela_protocol::ids::is_ulid;
use fotela_protocol::{AccountsDoc, LibraryId, Op};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

const PAGE: u32 = 50;
const MAX_PAGE: u32 = 200;
/// The most ids one request may name.
const MAX_IDS: usize = 1000;

#[derive(Deserialize)]
pub(crate) struct KeptQuery {
    after: Option<String>,
    limit: Option<u32>,
}

#[derive(Serialize)]
struct By {
    account_id: String,
    name: String,
}

#[derive(Serialize)]
struct Photo {
    asset_id: String,
    v: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    trashed: bool,
}

#[derive(Serialize)]
struct Kept {
    distinct_ids: Vec<String>,
    at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    by: Option<By>,
    photos: Vec<Photo>,
}

#[derive(Serialize, Default)]
struct Page {
    kept: Vec<Kept>,
    total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
}

/// The account an actor names; none for another actor, and for an account that is gone.
fn by(doc: &AccountsDoc, actor: &str) -> Option<By> {
    let id = actor.strip_prefix("user:")?;
    let account = doc.accounts.iter().find(|a| a.account_id.as_str() == id && !a.removed)?;
    Some(By {
        account_id: id.to_owned(),
        name: account.name.clone(),
    })
}

/// The decisions with exactly the same photos as one, as the list shows them.
fn kept_as_one(app: &App, doc: &AccountsDoc, group: &[Distinct]) -> fotela_core::Result<Kept> {
    // The first says when these photos were kept and by whom.
    let first = &group[0];
    let mut photos = Vec::with_capacity(first.assets.len());
    for id in &first.assets {
        if let Some(asset) = app.viewer.asset(id)? {
            photos.push(Photo {
                asset_id: asset.id,
                v: asset.version,
                trashed: asset.trashed_at.is_some(),
            });
        }
    }
    Ok(Kept {
        distinct_ids: group.iter().map(|d| d.distinct_id.clone()).collect(),
        at: first.at.clone(),
        by: by(doc, &first.actor),
        photos,
    })
}

/// The groups from the one after the decision numbered `after`, which are the ones made before it.
fn page(app: &App, lib: &LibraryId, after: Option<u64>, limit: usize) -> fotela_core::Result<Page> {
    let groups = app.viewer.reader()?.kept_groups(lib)?;
    let doc = app.auth.accounts();
    let mut page = Page {
        total: groups.len() as u64,
        ..Page::default()
    };
    let mut last = None;
    for group in groups.iter().filter(|g| after.is_none_or(|after| g[0].seq < after)) {
        if page.kept.len() == limit {
            page.next = last.map(|seq: u64| seq.to_string());
            break;
        }
        page.kept.push(kept_as_one(app, &doc, group)?);
        last = Some(group[0].seq);
    }
    Ok(page)
}

fn library(app: &App, slug: &str) -> Result<LibraryId, Failure> {
    app.auth
        .library(slug)
        .map(|l| l.library_id)
        .ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such library".into()))
}

fn abandoned() -> Failure {
    Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())
}

/// `GET /api/v1/libraries/{slug}/similar/kept?after=&limit=`.
pub(crate) async fn kept(
    State(app): State<Arc<App>>,
    Path(slug): Path<String>,
    Query(query): Query<KeptQuery>,
) -> Result<Response, Failure> {
    let after = query
        .after
        .map(|after| after.parse::<u64>())
        .transpose()
        .map_err(|_| Failure(StatusCode::BAD_REQUEST, "after is not a place in this list".into()))?;
    let limit = query.limit.unwrap_or(PAGE).clamp(1, MAX_PAGE) as usize;
    let lib = library(&app, &slug)?;
    let page = tokio::task::spawn_blocking(move || page(&app, &lib, after, limit))
        .await
        .map_err(|_| abandoned())??;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(page)).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    ids: Option<Vec<String>>,
    all: Option<bool>,
}

/// What a request asks to clear.
enum Which {
    All,
    Named(HashSet<String>),
}

fn parse(body: &[u8]) -> Result<Which, String> {
    let request: Request = serde_json::from_slice(body).map_err(|e| format!("the body is not as asked: {e}"))?;
    match (request.ids, request.all) {
        (None, Some(true)) => Ok(Which::All),
        (Some(ids), None) => {
            if ids.is_empty() || ids.len() > MAX_IDS {
                return Err(format!("give 1 to {MAX_IDS} ids"));
            }
            if let Some(id) = ids.iter().find(|id| !is_ulid(id)) {
                return Err(format!("{id:?} is not a ULID"));
            }
            Ok(Which::Named(ids.into_iter().collect()))
        }
        _ => Err("give either ids or \"all\": true".into()),
    }
}

/// Why a step was not done, where the writer may go on.
enum Undone {
    Unread(fotela_core::Error),
    Panicked,
}

type Step<T> = fotela_core::Result<Result<T, Undone>>;

/// `step` on the writer thread. Its outer error is the journal or the index failing part way, and
/// stops the writer.
fn on_writer<T: Send + 'static>(writer: &Writer, step: impl FnOnce(&Instance) -> Step<T> + Send + 'static) -> Step<T> {
    writer.run(move |inst| catch_unwind(AssertUnwindSafe(|| step(inst))).unwrap_or(Ok(Err(Undone::Panicked))))
}

/// Takes back these decisions. One that is not there any more is refused by itself, and passed
/// over.
fn take_back(inst: &Instance, slug: &str, ids: &[String], actor: &str) -> fotela_core::Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let items = ids.iter().map(|id| GroupItem {
        op: Op::AssetDistinctClear { distinct_id: id.clone() },
        op_id: None,
        actor: actor.to_owned(),
    });
    inst.submit_group(slug, items.collect())?;
    Ok(())
}

/// Clears the groups asked for, and says how many there were.
fn clear_groups(writer: &Writer, lib: LibraryId, slug: String, which: Which, actor: String) -> Step<usize> {
    let (in_first, by_first) = (slug.clone(), actor.clone());
    let first = on_writer(writer, move |inst| {
        let groups = match inst.kept_groups(&lib) {
            Ok(groups) => groups,
            Err(e) => return Ok(Err(Undone::Unread(e))),
        };
        let asked = |group: &&Vec<Distinct>| match &which {
            Which::All => true,
            Which::Named(ids) => group.iter().any(|d| ids.contains(&d.distinct_id)),
        };
        let picked: Vec<&Vec<Distinct>> = groups.iter().filter(asked).collect();
        let cleared = picked.len();
        let mut ids: Vec<String> = picked.into_iter().flatten().map(|d| d.distinct_id.clone()).collect();
        let rest = ids.split_off(ids.len().min(MAX_BATCH));
        take_back(inst, &in_first, &ids, &by_first)?;
        Ok(Ok((cleared, rest)))
    })?;
    let (cleared, rest) = match first {
        Ok(first) => first,
        Err(undone) => return Ok(Err(undone)),
    };
    for chunk in rest.chunks(MAX_BATCH) {
        let (slug, actor, ids) = (slug.clone(), actor.clone(), chunk.to_vec());
        let done = on_writer(writer, move |inst| {
            take_back(inst, &slug, &ids, &actor)?;
            Ok(Ok(()))
        })?;
        if let Err(undone) = done {
            return Ok(Err(undone));
        }
    }
    Ok(Ok(cleared))
}

/// `POST /api/v1/libraries/{slug}/similar/kept/clear` `{"ids": [...]}` or `{"all": true}`.
pub(crate) async fn clear(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(slug): Path<String>,
    body: Bytes,
) -> Result<Response, Failure> {
    let which = parse(&body).map_err(|why| Failure(StatusCode::BAD_REQUEST, why.into()))?;
    let lib = library(&app, &slug)?;
    let writer = app.writer.clone();
    let actor = identity.actor();
    let result = tokio::task::spawn_blocking(move || clear_groups(&writer, lib, slug, which, actor)).await;
    app.similar.changed();
    match result {
        Ok(Ok(Ok(cleared))) => Ok(([(header::CACHE_CONTROL, "no-store")], Json(json!({ "cleared": cleared }))).into_response()),
        Ok(Ok(Err(Undone::Unread(e)))) => {
            app.log(
                &format!("similar: the kept groups cannot be read: {e}"),
                "similar: the kept groups cannot be read",
            );
            Err(Failure(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the kept groups could not be read".into(),
            ))
        }
        Ok(Ok(Err(Undone::Panicked))) | Err(_) => Err(abandoned()),
        Ok(Err(e)) if e.is_refusal() => Err(e.into()),
        Ok(Err(e)) => Err(fail_stop(&app, &e)),
    }
}

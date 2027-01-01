//! The groups of a library, a page at a time.

use super::Published;
use crate::serve::{App, Failure, Path, Query};
use axum::Json;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use fotela_core::IndexReader;
use fotela_core::similar::{Group, How, Kind, Reason, SimilarPhoto, Uncertain};
use fotela_protocol::LibraryId;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

const PAGE: u32 = 50;
const MAX_PAGE: u32 = 200;
/// How long a list waits for the groups to be made again after a change.
const FRESH: Duration = Duration::from_secs(2);

#[derive(Deserialize)]
pub(crate) struct ListQuery {
    kind: Option<String>,
    only: Option<String>,
    after: Option<String>,
    limit: Option<u32>,
}

/// What a request asks of the list.
struct Asked {
    kind: Kind,
    only: Option<Uncertain>,
    /// The next page begins after the group whose newest photo this is.
    after: Option<(String, String)>,
    limit: usize,
}

impl Asked {
    fn parse(query: ListQuery) -> Result<Asked, String> {
        let kind = match query.kind.as_deref() {
            None | Some("copies") => Kind::Copies,
            Some("shots") => Kind::Shots,
            Some(_) => return Err("kind is copies or shots".into()),
        };
        let only = match query.only.as_deref() {
            None => None,
            Some("raw_pair") => Some(Uncertain::RawPair),
            Some("lined_up") => Some(Uncertain::LinedUp),
            Some("same_second") => Some(Uncertain::SameSecond),
            Some("kept_before") => Some(Uncertain::KeptBefore),
            Some("not_measured") => Some(Uncertain::NotMeasured),
            Some(_) => return Err("only is raw_pair, lined_up, same_second, kept_before or not_measured".into()),
        };
        let after = query
            .after
            .map(|after| {
                let place = after.split_once('~').ok_or("after is not a place in this list")?;
                Ok::<_, String>((place.0.to_owned(), place.1.to_owned()))
            })
            .transpose()?;
        // Held within the bounds, as the other lists hold theirs.
        let limit = query.limit.unwrap_or(PAGE).clamp(1, MAX_PAGE);
        Ok(Asked {
            kind,
            only,
            after,
            limit: limit as usize,
        })
    }
}

#[derive(Serialize)]
struct Match {
    asset_id: String,
    how: How,
}

#[derive(Serialize)]
struct Photo {
    asset_id: String,
    v: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
    bytes: u64,
    mime: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    captured: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    camera: Option<String>,
    position: bool,
    video: bool,
    named_faces: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    matches: Vec<Match>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    kept_with: Vec<String>,
}

#[derive(Serialize)]
struct Choices {
    recommended: String,
    largest: String,
    smallest: String,
    best: String,
}

#[derive(Serialize)]
struct Listed {
    id: String,
    kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<&'static str>,
    photos: Vec<Photo>,
    choices: Choices,
    reason: Reason,
    less_certain: Vec<Uncertain>,
    decided: u64,
}

#[derive(Serialize, Default)]
struct LessCertain {
    lined_up: u64,
    same_second: u64,
    kept_before: u64,
    raw_pair: u64,
    not_measured: u64,
}

impl LessCertain {
    fn count(&mut self, uncertain: &[Uncertain]) {
        for why in uncertain {
            *match why {
                Uncertain::LinedUp => &mut self.lined_up,
                Uncertain::SameSecond => &mut self.same_second,
                Uncertain::KeptBefore => &mut self.kept_before,
                Uncertain::RawPair => &mut self.raw_pair,
                Uncertain::NotMeasured => &mut self.not_measured,
            } += 1;
        }
    }
}

#[derive(Serialize, Default)]
struct Page {
    groups: Vec<Listed>,
    total: u64,
    less_certain: LessCertain,
    external: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
}

/// Where a group is in the list, which is by the import of its newest photo, the newest first.
/// Settling other groups does not move it.
fn place<'a>(photos: &'a [SimilarPhoto], group: &Group) -> (&'a str, &'a str) {
    let newest = group.cluster.photos.last().map(|&i| &photos[i]);
    newest.map_or(("", ""), |p| (&p.imported_at, &p.asset_id))
}

/// A group as the page shows it; none when a photo of it went just now.
fn listed(
    app: &App,
    reader: &IndexReader,
    lib: &LibraryId,
    published: &Published,
    group: &Group,
) -> fotela_core::Result<Option<Listed>> {
    let all = &published.photos;
    let id = |i: usize| all[i].asset_id.clone();
    let members = &group.cluster.photos;
    let ids: Vec<String> = members.iter().map(|&i| id(i)).collect();
    let faces = reader.similar_named_faces(lib, &ids)?;
    let mut photos = Vec::with_capacity(members.len());
    for (&i, named_faces) in members.iter().zip(faces) {
        let Some(asset) = app.viewer.asset(&all[i].asset_id)? else {
            return Ok(None);
        };
        if asset.id != all[i].asset_id || asset.trashed_at.is_some() {
            return Ok(None);
        }
        let matches = group.cluster.matches.iter().filter_map(|m| {
            let other = match i {
                _ if m.a == i => m.b,
                _ if m.b == i => m.a,
                _ => return None,
            };
            Some(Match {
                asset_id: id(other),
                how: m.how,
            })
        });
        let kept_with = group.kept_with.iter().filter_map(|&(a, b)| match i {
            _ if a == i => Some(id(b)),
            _ if b == i => Some(id(a)),
            _ => None,
        });
        photos.push(Photo {
            asset_id: asset.id,
            v: asset.version,
            width: asset.width,
            height: asset.height,
            bytes: all[i].bytes,
            mime: asset.mime,
            name: asset.name,
            captured: asset.captured,
            camera: asset
                .camera_make
                .zip(asset.camera_model)
                .map(|(make, model)| format!("{make} {model}")),
            position: asset.gps.is_some(),
            video: asset.live_video,
            named_faces,
            matches: match group.cluster.kind {
                Kind::Copies => matches.collect(),
                Kind::Shots => Vec::new(),
            },
            kept_with: kept_with.collect(),
        });
    }
    let choices = &group.choices;
    Ok(Some(Listed {
        id: group.id.clone(),
        kind: group.cluster.kind,
        label: (!group.cluster.raw_pairs.is_empty()).then_some("raw_and_jpeg"),
        photos,
        choices: Choices {
            recommended: id(choices.recommended),
            largest: id(choices.largest),
            smallest: id(choices.smallest),
            best: id(choices.best),
        },
        reason: choices.reason,
        less_certain: group.uncertain.clone(),
        decided: group.decided,
    }))
}

/// The page asked for of what was published. What the thread published can be older than the
/// index, so every group is held against it before it is counted.
fn page(app: &App, lib: &LibraryId, asked: &Asked) -> fotela_core::Result<Page> {
    let mut page = Page::default();
    let Some(published) = app.similar.published(lib) else {
        return Ok(page);
    };
    let photos = &published.photos;
    let narrowed: Vec<&Group> = published
        .groups
        .iter()
        .filter(|g| g.cluster.kind == asked.kind && asked.only.is_none_or(|only| g.uncertain.contains(&only)))
        .collect();
    let checked: Vec<(Vec<String>, u64)> = narrowed
        .iter()
        .map(|g| {
            let ids = g.cluster.photos.iter().map(|&i| photos[i].asset_id.clone());
            (ids.collect(), g.decided)
        })
        .collect();
    let reader = app.viewer.reader()?;
    let standing = reader.similar_standing(lib, &checked)?;
    let mut last = None;
    for (group, _) in narrowed.into_iter().zip(standing).filter(|(_, stands)| *stands) {
        page.total += 1;
        page.less_certain.count(&group.uncertain);
        let at = place(photos, group);
        if asked
            .after
            .as_ref()
            .is_some_and(|(when, id)| at >= (when.as_str(), id.as_str()))
        {
            continue;
        }
        if page.groups.len() == asked.limit {
            page.next = last.map(|(when, id)| format!("{when}~{id}"));
        } else if let Some(shown) = listed(app, &reader, lib, &published, group)? {
            page.groups.push(shown);
            last = Some(at);
        }
    }
    Ok(page)
}

/// `GET /api/v1/libraries/{slug}/similar?kind=&only=&after=&limit=`.
pub(crate) async fn list(
    State(app): State<Arc<App>>,
    Path(slug): Path<String>,
    Query(query): Query<ListQuery>,
) -> Result<Response, Failure> {
    let asked = Asked::parse(query).map_err(|why| Failure(StatusCode::BAD_REQUEST, why.into()))?;
    let library = app
        .auth
        .library(&slug)
        .ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such library".into()))?;
    let page = tokio::task::spawn_blocking(move || {
        app.similar.fresh(FRESH);
        let mut page = page(&app, &library.library_id, &asked)?;
        page.external = library.external_root.is_some();
        Ok::<_, fotela_core::Error>(page)
    })
    .await
    .map_err(|_| Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()))??;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(page)).into_response())
}

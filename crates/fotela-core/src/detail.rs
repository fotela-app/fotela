//! One asset with everything the index holds about it ([`Viewer::asset`]).

use crate::view::version_of;
use crate::{Borders, Landmarks, Place, Result, Viewer};
use fotela_index as index;
use fotela_protocol::Exposure;
use fotela_protocol::sidecar::role;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Gps {
    pub lat: f64,
    pub lon: f64,
}

/// One of an asset's files. Where it is stored is never part of this.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AssetFile {
    pub role: String,
    pub mime: String,
    pub size: u64,
    pub content_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AssetDetail {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_offset_min: Option<i32>,
    pub sort_ts: i64,
    pub imported_at: String,
    /// Of the primary file.
    pub mime: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orientation: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gps: Option<Gps>,
    /// The names of where it was taken, while place names are on and it was looked up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera_make: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera_model: Option<String>,
    /// `lens_model` to `exposure_bias_ev`, each when known, as the sidecar has them.
    #[serde(flatten)]
    pub exposure: Exposure,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// 1 to 5, when rated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<u8>,
    pub favorite: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trashed_at: Option<String>,
    pub tags: Vec<String>,
    pub albums: Vec<String>,
    pub files: Vec<AssetFile>,
    /// Whether the asset has a video half (a Live Photo).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub live_video: bool,
    /// Whether a thumbnail can be made of this type at all.
    pub thumb: bool,
    /// Whether a full-size JPEG copy can be made of the primary file.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub copy: bool,
    /// As in `TimelineItem`: width over height as shown, when the size is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aspect: Option<f64>,
    /// As in `TimelineItem`.
    pub version: String,
}

/// The one shape of an asset's detail, for the route and for the changes feed.
pub(crate) fn detail_of(row: index::DetailRow, borders: Option<&Borders>, landmarks: Option<&Landmarks>) -> AssetDetail {
    // A file that cannot be read shows the photo without its names. Landmarks are a part of place
    // names: without borders there are none.
    let place = borders.and_then(|borders| {
        let place = row.place.as_ref().and_then(|p| borders.place(p).ok().flatten());
        let marked = row.landmark.as_ref().zip(landmarks).and_then(|(m, l)| l.names(m).ok());
        let (landmark, near) = marked.unwrap_or_default();
        Place::with(place, landmark, near)
    });
    let files: Vec<AssetFile> = row
        .files
        .into_iter()
        .map(|f| AssetFile {
            role: f.role,
            mime: f.mime,
            size: f.size,
            content_hash: f.content_hash,
            name: f.original_name,
        })
        .collect();
    // The index only answers an asset that has a primary file, and lists it first.
    let primary = files.iter().find(|f| f.role == role::PRIMARY).unwrap_or(&files[0]);
    let (mime, name) = (primary.mime.clone(), primary.name.clone());
    let version = version_of(&primary.content_hash, row.orientation);
    AssetDetail {
        thumb: fotela_media::can_thumbnail(&mime),
        copy: fotela_media::can_copy(&mime),
        aspect: fotela_media::shown_aspect(&mime, row.width.zip(row.height), row.orientation, row.rotation),
        live_video: files.iter().any(|f| f.role == role::LIVE_VIDEO),
        version,
        mime,
        name,
        id: row.asset_id,
        captured: row.captured_local,
        captured_offset_min: row.captured_offset,
        sort_ts: row.sort_ts,
        imported_at: row.imported_at,
        duration_ms: row.duration_ms,
        width: row.width,
        height: row.height,
        orientation: row.orientation,
        gps: row.lat.zip(row.lon).map(|(lat, lon)| Gps { lat, lon }),
        place,
        camera_make: row.camera_make,
        camera_model: row.camera_model,
        exposure: row.exposure,
        title: row.title,
        description: row.description,
        rating: row.rating,
        favorite: row.favorite,
        trashed_at: row.trashed_at,
        tags: row.tags,
        albums: row.albums,
        files,
    }
}

impl Viewer {
    /// Everything the index holds about one asset, trashed or not. A merged asset's old id
    /// answers with the asset it was merged into. Any string is accepted and, when it names
    /// nothing, not found.
    pub fn asset(&self, asset_id: &str) -> Result<Option<AssetDetail>> {
        let (borders, landmarks) = (self.places(), self.landmarks());
        let ix = self.index.lock().unwrap();
        let conn = ix.conn();
        let Some(lib) = index::asset_library(conn, asset_id)? else {
            return Ok(None);
        };
        let id = index::resolve_alias(conn, &lib, asset_id)?;
        // A guest's file a writer has not let in is no one's to see yet.
        Ok(index::asset_detail(conn, &lib, &id)?
            .filter(|row| !row.waiting)
            .map(|row| detail_of(row, borders.as_deref(), landmarks.as_deref())))
    }

    /// The asset's detail as an account it is shown to sees it: `None` unless it is shown;
    /// `albums` only those shown to the account; `tags` empty; `favorite` false; no `rating`.
    pub fn asset_as_shown(&self, asset_id: &str, account_id: &str) -> Result<Option<AssetDetail>> {
        self.asset_as_shown_to(asset_id, account_id, &[])
    }

    /// As [`Viewer::asset_as_shown`], for an account in `groups`.
    pub fn asset_as_shown_to(&self, asset_id: &str, account_id: &str, groups: &[String]) -> Result<Option<AssetDetail>> {
        let (borders, landmarks) = (self.places(), self.landmarks());
        let ix = self.index.lock().unwrap();
        let conn = ix.conn();
        let Some(lib) = index::asset_library(conn, asset_id)? else {
            return Ok(None);
        };
        let id = index::resolve_alias(conn, &lib, asset_id)?;
        let albums = index::albums_shown_holding_to(conn, &id, account_id, groups)?;
        if albums.is_empty() {
            return Ok(None);
        }
        Ok(index::asset_detail(conn, &lib, &id)?.map(|row| {
            let mut d = detail_of(row, borders.as_deref(), landmarks.as_deref());
            d.albums = albums;
            d.tags = Vec::new();
            d.favorite = false;
            d.rating = None;
            d
        }))
    }
}

/// One file of an album taken whole (`Viewer::album_files`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumFile {
    pub asset_id: String,
    /// Which file of the asset: the primary first, then a Live Photo's video, the RAW, the edit.
    pub role: String,
    /// The name it was imported under, if recorded.
    pub name: Option<String>,
    pub mime: String,
    pub size: u64,
    /// The local wall clock of the capture (`YYYY-MM-DDTHH:MM:SS`), or the import time when the
    /// asset has no date.
    pub when: String,
}

impl Viewer {
    /// The title of an album and every file of its assets not in the trash, in the album's order
    /// (that of [`Viewer::album_page`]). `None` when there is no such album.
    pub fn album_files(&self, album_id: &str) -> Result<Option<(String, Vec<AlbumFile>)>> {
        let ix = self.index.lock().unwrap();
        let conn = ix.conn();
        let Some((lib, album)) = index::album_by_id(conn, album_id)? else {
            return Ok(None);
        };
        let ids = index::collection_ids(conn, &lib, &index::Collection::Album(album_id.to_owned()))?;
        let rank = |role: &str| {
            [role::PRIMARY, role::LIVE_VIDEO, role::RAW, role::EDITED]
                .iter()
                .position(|r| *r == role)
                .unwrap_or(4)
        };
        let mut files = Vec::new();
        for id in ids {
            let Some(row) = index::asset_detail(conn, &lib, &id)? else {
                continue;
            };
            let when = row.captured_local.clone().unwrap_or_else(|| row.imported_at.clone());
            let mut own: Vec<AlbumFile> = row
                .files
                .into_iter()
                .map(|f| AlbumFile {
                    asset_id: row.asset_id.clone(),
                    role: f.role,
                    name: f.original_name,
                    mime: f.mime,
                    size: f.size,
                    when: when.clone(),
                })
                .collect();
            own.sort_by_key(|f| rank(&f.role));
            files.extend(own);
        }
        Ok(Some((album.title, files)))
    }
}

//! One asset with everything the index holds about it ([`Viewer::asset`]).

use crate::view::version_of;
use crate::{Result, Viewer};
use fotela_index as index;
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera_make: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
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
    /// As in `TimelineItem`: width over height as shown, when the size is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aspect: Option<f64>,
    /// As in `TimelineItem`.
    pub version: String,
}

/// The one shape of an asset's detail, for the route and for the changes feed.
pub(crate) fn detail_of(row: index::DetailRow) -> AssetDetail {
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
        camera_make: row.camera_make,
        camera_model: row.camera_model,
        title: row.title,
        description: row.description,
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
        let ix = self.index.lock().unwrap();
        let conn = ix.conn();
        let Some(lib) = index::asset_library(conn, asset_id)? else {
            return Ok(None);
        };
        let id = index::resolve_alias(conn, &lib, asset_id)?;
        Ok(index::asset_detail(conn, &lib, &id)?.map(detail_of))
    }
}

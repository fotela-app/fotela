//! Everything the index holds about one asset, for showing it alone. Nothing here writes, and
//! nothing here selects where a file is stored.

use crate::{Marked, Placed, Result};
use fotela_protocol::{Exposure, LibraryId, sidecar::role};
use rusqlite::{Connection, OptionalExtension, params};

/// One file of an asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailFile {
    pub role: String,
    pub mime: String,
    pub size: u64,
    pub content_hash: String,
    pub original_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DetailRow {
    pub asset_id: String,
    pub captured_local: Option<String>,
    pub captured_offset: Option<i32>,
    pub sort_ts: i64,
    pub imported_at: String,
    pub duration_ms: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub orientation: Option<u32>,
    /// A video's quarter turn, degrees clockwise.
    pub rotation: Option<u32>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// What was found for this very position, in the border file `file` names.
    pub place: Option<Placed>,
    /// What the landmark file says of it, likewise.
    pub landmark: Option<Marked>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub exposure: Exposure,
    pub title: Option<String>,
    pub description: Option<String>,
    /// 1 to 5.
    pub rating: Option<u8>,
    pub favorite: bool,
    pub trashed_at: Option<String>,
    /// A guest's file a writer has not let in (`asset.guest`); every read but the album's waiting
    /// list treats it as absent.
    pub waiting: bool,
    /// The name the guest gave, for a file that came through a collect link.
    pub guest_name: Option<String>,
    /// Tag names, ordered by their folded form.
    pub tags: Vec<String>,
    /// Album ids, ordered.
    pub albums: Vec<String>,
    /// The primary first, then by role, then by content hash.
    pub files: Vec<DetailFile>,
}

/// The asset with exactly this id in `lib` (no alias is followed), trashed or not. `None` when
/// there is no such asset in that library or it has no primary file.
pub fn asset_detail(conn: &Connection, lib: &LibraryId, asset_id: &str) -> Result<Option<DetailRow>> {
    let mut row = conn
        .prepare_cached(
            "SELECT a.asset_id, a.captured_local, a.captured_offset, a.sort_ts, a.imported_at, a.duration_ms,
                    a.width, a.height, a.orientation, a.lat, a.lon, a.camera_make, a.camera_model,
                    a.title, a.description, a.favorite, a.trashed_at, a.rotation,
                    a.rating,
                    a.lens_model, a.focal_length_mm, a.focal_length_35mm, a.f_number, a.exposure_time, a.iso,
                    a.exposure_bias_ev, a.waiting, a.guest_name,
                    p.file, p.town, p.region, p.country,
                    m.file, m.landmark, m.sight
             FROM asset a
             LEFT JOIN asset_place p ON p.asset_id = a.asset_id AND p.lat = a.lat AND p.lon = a.lon
             LEFT JOIN asset_landmark m ON m.asset_id = a.asset_id AND m.lat = a.lat AND m.lon = a.lon
             WHERE a.asset_id = ?1 AND a.library_id = ?2
               AND EXISTS (SELECT 1 FROM blob b WHERE b.asset_id = a.asset_id AND b.role = ?3)",
        )?
        .query_row(params![asset_id, lib.as_str(), role::PRIMARY], |r| {
            let u32_of = |i: usize| -> rusqlite::Result<Option<u32>> {
                Ok(r.get::<_, Option<i64>>(i)?.and_then(|v| u32::try_from(v).ok()))
            };
            Ok(DetailRow {
                asset_id: r.get(0)?,
                captured_local: r.get(1)?,
                captured_offset: r.get::<_, Option<i64>>(2)?.and_then(|v| i32::try_from(v).ok()),
                sort_ts: r.get(3)?,
                imported_at: r.get(4)?,
                duration_ms: r.get::<_, Option<i64>>(5)?.map(|d| d as u64),
                width: u32_of(6)?,
                height: u32_of(7)?,
                orientation: u32_of(8)?,
                lat: r.get(9)?,
                lon: r.get(10)?,
                place: match r.get::<_, Option<String>>(28)? {
                    None => None,
                    Some(file) => Some(Placed {
                        file,
                        town: r.get(29)?,
                        region: r.get(30)?,
                        country: r.get(31)?,
                    }),
                },
                landmark: match r.get::<_, Option<String>>(32)? {
                    None => None,
                    Some(file) => Some(Marked {
                        file,
                        landmark: r.get(33)?,
                        sight: r.get(34)?,
                    }),
                },
                camera_make: r.get(11)?,
                camera_model: r.get(12)?,
                exposure: Exposure {
                    lens_model: r.get(19)?,
                    focal_length_mm: r.get(20)?,
                    focal_length_35mm: u32_of(21)?,
                    f_number: r.get(22)?,
                    exposure_time: r.get(23)?,
                    iso: u32_of(24)?,
                    exposure_bias_ev: r.get(25)?,
                },
                title: r.get(13)?,
                description: r.get(14)?,
                rating: r.get(18)?,
                favorite: r.get(15)?,
                trashed_at: r.get(16)?,
                waiting: r.get(26)?,
                guest_name: r.get(27)?,
                rotation: u32_of(17)?,
                tags: Vec::new(),
                albums: Vec::new(),
                files: Vec::new(),
            })
        })
        .optional()?;
    let Some(d) = row.as_mut() else {
        return Ok(None);
    };
    d.tags = conn
        .prepare_cached(
            "SELECT t.name FROM asset_tag x JOIN tag t ON t.tag_id = x.tag_id
             WHERE x.asset_id = ?1 ORDER BY t.fold",
        )?
        .query_map([asset_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    d.albums = conn
        .prepare_cached("SELECT album_id FROM album_asset WHERE asset_id = ?1 ORDER BY album_id")?
        .query_map([asset_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    d.files = conn
        .prepare_cached(
            "SELECT role, mime, size, content_hash, original_name FROM blob WHERE asset_id = ?1
             ORDER BY role = ?2 DESC, role, content_hash",
        )?
        .query_map(params![asset_id, role::PRIMARY], |r| {
            Ok(DetailFile {
                role: r.get(0)?,
                mime: r.get(1)?,
                size: r.get::<_, i64>(2)? as u64,
                content_hash: r.get(3)?,
                original_name: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(row)
}

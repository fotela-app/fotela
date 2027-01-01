//! What the search for similar photos asks of the index.

use crate::{IndexError, Result, source};
use fotela_protocol::{ContentHash, LibraryId, LocalDateTime, sidecar::role};
use rusqlite::{Connection, params};

/// A capture time as the file records it (its sidecar), not as a person corrected it: a copy keeps
/// the time of its original or loses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Taken {
    pub local: LocalDateTime,
    pub offset_min: Option<i32>,
}

/// A photo similar ones are looked for of: an image that is neither in the trash nor waiting for
/// review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimilarPhoto {
    pub asset_id: String,
    pub content_hash: ContentHash,
    /// The EXIF orientation the photo is turned by.
    pub orientation: Option<u32>,
    pub mime: String,
    /// The bytes of its picture, without a Live Photo's video.
    pub bytes: u64,
    /// Width and height in pixels, as stored.
    pub size: Option<(u32, u32)>,
    pub taken: Option<Taken>,
    /// The make and the model, when the file names both.
    pub camera: Option<(String, String)>,
    /// The file's original name.
    pub name: Option<String>,
    pub has_position: bool,
    /// It is a Live Photo with its video half.
    pub has_video: bool,
    pub imported_at: String,
}

/// The photos of `lib` similar ones are looked for of, in the order they came.
pub fn similar_photos(conn: &Connection, lib: &LibraryId) -> Result<Vec<SimilarPhoto>> {
    let mut stmt = conn.prepare_cached(
        "SELECT a.asset_id, b.content_hash, a.orientation, b.mime, b.size, a.width, a.height,
                json_extract(f.value, '$.local'), json_extract(f.value, '$.offset_min'),
                a.camera_make, a.camera_model, b.original_name, a.lat IS NOT NULL AND a.lon IS NOT NULL,
                EXISTS (SELECT 1 FROM blob v WHERE v.asset_id = a.asset_id AND v.role = ?4), a.imported_at
         FROM asset a JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?2
         LEFT JOIN asset_field f ON f.asset_id = a.asset_id AND f.name = 'captured' AND f.source = ?3
         WHERE a.library_id = ?1 AND a.trashed_at IS NULL AND a.waiting = 0 AND b.mime LIKE 'image/%'
         ORDER BY a.imported_at, a.asset_id",
    )?;
    let mut rows = stmt.query(params![lib.as_str(), role::PRIMARY, source::EXIF, role::LIVE_VIDEO])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let side = |v: Option<i64>| v.and_then(|v| u32::try_from(v).ok()).filter(|&v| v > 0);
        let local = r.get::<_, Option<String>>(7)?.and_then(|l| LocalDateTime::parse(&l));
        let offset = r.get::<_, Option<i64>>(8)?.and_then(|o| i32::try_from(o).ok());
        out.push(SimilarPhoto {
            asset_id: r.get(0)?,
            content_hash: ContentHash::parse(&r.get::<_, String>(1)?).map_err(|e| IndexError::Other(e.to_string()))?,
            orientation: r.get::<_, Option<i64>>(2)?.and_then(|o| u32::try_from(o).ok()),
            mime: r.get(3)?,
            bytes: r.get::<_, i64>(4)?.try_into().unwrap_or(0),
            size: side(r.get(5)?).zip(side(r.get(6)?)),
            taken: local.map(|local| Taken {
                local,
                offset_min: offset,
            }),
            camera: r.get::<_, Option<String>>(9)?.zip(r.get(10)?),
            name: r.get(11)?,
            has_position: r.get(12)?,
            has_video: r.get(13)?,
            imported_at: r.get(14)?,
        });
    }
    Ok(out)
}

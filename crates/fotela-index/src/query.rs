//! Read-only queries for showing a library. Nothing here writes.

use crate::{IndexError, Result};
use fotela_protocol::journal::{FaceBox, FaceRef};
use fotela_protocol::{ContentHash, LibraryId, Locator, sidecar::role};
use rusqlite::{Connection, OptionalExtension, params};

/// Position of one asset in a timeline; the next page starts after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineCursor {
    pub sort_ts: i64,
    pub asset_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineRow {
    pub asset_id: String,
    pub sort_ts: i64,
    /// Wall-clock capture time, `None` for an undated asset.
    pub captured_local: Option<String>,
    pub duration_ms: Option<u64>,
    /// EXIF orientation, 1 to 8.
    pub orientation: Option<u32>,
    /// The stored size, not turned, when the file says it.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// A video's quarter turn, degrees clockwise.
    pub rotation: Option<u32>,
    /// Of the primary blob.
    pub mime: String,
    pub content_hash: String,
    pub original_name: Option<String>,
    /// Whether the asset has a `live_video` blob.
    pub live_video: bool,
    /// Whether the asset is a favourite.
    pub favorite: bool,
}

/// The columns every query returning [`TimelineRow`] selects first, in this
/// order; `?PRIMARY` and `?LIVE` name the two roles' parameters.
const ROW_COLUMNS: &str = "a.asset_id, a.sort_ts, a.captured_local, a.duration_ms, b.mime, b.content_hash, b.original_name,
     a.orientation, EXISTS (SELECT 1 FROM blob v WHERE v.asset_id = a.asset_id AND v.role = ?LIVE),
     a.width, a.height, a.rotation, a.favorite";
/// How many columns [`ROW_COLUMNS`] is.
const ROW_WIDTH: usize = 13;

fn small(r: &rusqlite::Row<'_>, i: usize) -> rusqlite::Result<Option<u32>> {
    Ok(r.get::<_, Option<i64>>(i)?.and_then(|v| u32::try_from(v).ok()))
}

fn row_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<TimelineRow> {
    Ok(TimelineRow {
        asset_id: r.get(0)?,
        sort_ts: r.get(1)?,
        captured_local: r.get(2)?,
        duration_ms: r.get::<_, Option<i64>>(3)?.map(|d| d as u64),
        mime: r.get(4)?,
        content_hash: r.get(5)?,
        original_name: r.get(6)?,
        orientation: small(r, 7)?,
        live_video: r.get(8)?,
        width: small(r, 9)?,
        height: small(r, 10)?,
        rotation: small(r, 11)?,
        favorite: r.get::<_, i64>(12)? != 0,
    })
}

/// `sql` with the row columns put in place of `{ROW}` and the roles' parameters numbered.
fn with_row_columns(sql: &str, primary: usize, live: usize) -> String {
    sql.replace("{ROW}", ROW_COLUMNS)
        .replace("?PRIMARY", &format!("?{primary}"))
        .replace("?LIVE", &format!("?{live}"))
}

const TIMELINE_SQL: &str = "SELECT {ROW}
     FROM asset a JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?PRIMARY
     WHERE a.library_id = ?1 AND a.trashed_at IS NULL AND a.waiting = 0
       AND (a.captured_local IS NULL) = ?2
       AND a.sort_ts <= ?3 AND (a.sort_ts < ?3 OR a.asset_id > ?4)
     ORDER BY a.sort_ts DESC, a.asset_id
     LIMIT ?5";

/// One page of a library's timeline, newest first, without trashed assets.
///
/// Dated and undated assets are two separate timelines: an undated asset
/// sorts by its import time, which says nothing about when it was taken.
/// The order is `(sort_ts DESC, asset_id ASC)`; the id breaks ties, of which
/// there are many (a burst within one second, or everything undated from one
/// import).
pub fn timeline(
    conn: &Connection,
    lib: &LibraryId,
    undated: bool,
    after: Option<&TimelineCursor>,
    limit: u32,
) -> Result<Vec<TimelineRow>> {
    let (ts, id) = match after {
        Some(c) => (c.sort_ts, c.asset_id.as_str()),
        // Before every possible row.
        None => (i64::MAX, ""),
    };
    let mut stmt = conn.prepare_cached(&with_row_columns(TIMELINE_SQL, 6, 7))?;
    let rows = stmt
        .query_map(
            params![lib.as_str(), undated, ts, id, limit, role::PRIMARY, role::LIVE_VIDEO],
            row_of,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// `(dated, undated)` assets a timeline will show.
pub fn timeline_counts(conn: &Connection, lib: &LibraryId) -> Result<(u64, u64)> {
    Ok(conn.query_row(
        "SELECT count(a.captured_local), count(*) - count(a.captured_local)
         FROM asset a JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?2
         WHERE a.library_id = ?1 AND a.trashed_at IS NULL AND a.waiting = 0",
        params![lib.as_str(), role::PRIMARY],
        |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)),
    )?)
}

/// How many dated assets a month holds, by the local wall clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthCount {
    /// `YYYY-MM`.
    pub month: String,
    pub count: u64,
}

const MONTHS_SQL: &str = "SELECT substr(a.captured_local, 1, 7)
     FROM asset a JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?2
     WHERE a.library_id = ?1 AND a.trashed_at IS NULL AND a.waiting = 0 AND a.captured_local IS NOT NULL
     ORDER BY a.captured_local DESC";

/// The months of a library's dated timeline, newest first, each with how many
/// assets not in the trash it holds. A month is that of the wall-clock capture
/// time, so a photo taken late on the 31st in one zone and one taken early on
/// the 1st in another are in the months their own clocks said, whatever their
/// order in UTC. The counts add up to the first of [`timeline_counts`].
///
/// The rows are read in the index's order and counted here, which costs no
/// sort; grouping in SQL would sort every row by the month.
pub fn months(conn: &Connection, lib: &LibraryId) -> Result<Vec<MonthCount>> {
    let mut out: Vec<MonthCount> = Vec::new();
    let mut stmt = conn.prepare_cached(MONTHS_SQL)?;
    let mut rows = stmt.query(params![lib.as_str(), role::PRIMARY])?;
    while let Some(r) = rows.next()? {
        let month: String = r.get(0)?;
        match out.last_mut() {
            Some(last) if last.month == month => last.count += 1,
            _ => out.push(MonthCount { month, count: 1 }),
        }
    }
    Ok(out)
}

/// Position of one asset in a month; the next page starts after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthCursor {
    pub captured_local: String,
    pub asset_id: String,
}

const MONTH_SQL: &str = "SELECT {ROW}
     FROM asset a JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?PRIMARY
     WHERE a.library_id = ?1 AND a.trashed_at IS NULL AND a.waiting = 0
       AND a.captured_local >= ?2
       AND a.captured_local <= ?3 AND (a.captured_local < ?3 OR a.asset_id > ?4)
     ORDER BY a.captured_local DESC, a.asset_id
     LIMIT ?5";

/// The month after `month`, both `YYYY-MM`.
fn month_after(month: &str) -> String {
    let year: u32 = month[..4].parse().unwrap_or(0);
    let m: u32 = month[5..7].parse().unwrap_or(0);
    if m >= 12 {
        format!("{:04}-01", year + 1)
    } else {
        format!("{year:04}-{:02}", m + 1)
    }
}

/// One page of one month of a library's dated timeline, without trashed assets.
///
/// `month` is `YYYY-MM`, already checked by the caller. The order is
/// `(captured_local DESC, asset_id ASC)`, the wall clock and not UTC, so that
/// a month's rows are those [`months`] counted for it.
pub fn month(
    conn: &Connection,
    lib: &LibraryId,
    month: &str,
    after: Option<&MonthCursor>,
    limit: u32,
) -> Result<Vec<TimelineRow>> {
    debug_assert!(month.len() == 7 && month.as_bytes()[4] == b'-', "{month}");
    let end = month_after(month);
    let (local, id) = match after {
        Some(c) => (c.captured_local.as_str(), c.asset_id.as_str()),
        // Before every row of the month: no wall clock equals `YYYY-MM` itself.
        None => (end.as_str(), ""),
    };
    let mut stmt = conn.prepare_cached(&with_row_columns(MONTH_SQL, 6, 7))?;
    let rows = stmt
        .query_map(
            params![lib.as_str(), month, local, id, limit, role::PRIMARY, role::LIVE_VIDEO],
            row_of,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Position of one asset in a library's trash; the next page starts after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashCursor {
    pub trashed_at: String,
    pub asset_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashRow {
    pub row: TimelineRow,
    pub trashed_at: String,
}

/// One page of a library's trash, most recently trashed first. A guest's file that waits (left
/// out by a writer) is in it only `with_waiting`: for the library's writers.
///
/// The order is `(trashed_at DESC, asset_id ASC)`; `trashed_at` is text in one
/// fixed UTC form, so it compares as text, and the id breaks ties.
pub fn trash(
    conn: &Connection,
    lib: &LibraryId,
    after: Option<&TrashCursor>,
    limit: u32,
    with_waiting: bool,
) -> Result<Vec<TrashRow>> {
    let (ts, id) = match after {
        Some(c) => (c.trashed_at.as_str(), c.asset_id.as_str()),
        // Before every possible row: '~' sorts after every digit.
        None => ("~", ""),
    };
    let mut stmt = conn.prepare_cached(&with_row_columns(
        "SELECT {ROW}, a.trashed_at
         FROM asset a JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?PRIMARY
         WHERE a.library_id = ?1 AND a.trashed_at IS NOT NULL AND (?7 OR a.waiting = 0)
           AND a.trashed_at <= ?2 AND (a.trashed_at < ?2 OR a.asset_id > ?3)
         ORDER BY a.trashed_at DESC, a.asset_id
         LIMIT ?4",
        5,
        6,
    ))?;
    let rows = stmt
        .query_map(
            params![lib.as_str(), ts, id, limit, role::PRIMARY, role::LIVE_VIDEO, with_waiting],
            |r| {
                Ok(TrashRow {
                    row: row_of(r)?,
                    trashed_at: r.get(ROW_WIDTH)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// How many assets `trash` lists in all, guests' waiting files only `with_waiting`.
pub fn trash_count(conn: &Connection, lib: &LibraryId, with_waiting: bool) -> Result<u64> {
    Ok(conn
        .prepare_cached(
            "SELECT count(*) FROM asset a JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?2
             WHERE a.library_id = ?1 AND a.trashed_at IS NOT NULL AND (?3 OR a.waiting = 0)",
        )?
        .query_row(params![lib.as_str(), role::PRIMARY, with_waiting], |r| r.get::<_, i64>(0))? as u64)
}

/// An asset in the trash that has been there long enough to be purged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expired {
    pub asset_id: String,
    pub trashed_at: String,
    /// The sizes of all the asset's blobs added up.
    pub bytes: u64,
}

/// Assets of the library trashed at or before `not_after`, oldest first, then
/// by id. An asset without a primary blob is included.
pub fn expired(conn: &Connection, lib: &LibraryId, not_after: &str) -> Result<Vec<Expired>> {
    let mut stmt = conn.prepare_cached(
        "SELECT a.asset_id, a.trashed_at,
                COALESCE((SELECT sum(b.size) FROM blob b WHERE b.asset_id = a.asset_id), 0)
         FROM asset a
         WHERE a.library_id = ?1 AND a.trashed_at IS NOT NULL AND a.trashed_at <= ?2
         ORDER BY a.trashed_at, a.asset_id",
    )?;
    let rows = stmt
        .query_map(params![lib.as_str(), not_after], |r| {
            Ok(Expired {
                asset_id: r.get(0)?,
                trashed_at: r.get(1)?,
                bytes: r.get::<_, i64>(2)? as u64,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The asset holding this content under any role, if that asset is in the trash.
pub fn trashed_with(conn: &Connection, lib: &LibraryId, hash: &ContentHash) -> Result<Option<String>> {
    Ok(conn
        .prepare_cached(
            "SELECT a.asset_id FROM blob b JOIN asset a ON a.asset_id = b.asset_id
             WHERE b.library_id = ?1 AND b.content_hash = ?2 AND a.library_id = ?1 AND a.trashed_at IS NOT NULL
             ORDER BY a.asset_id LIMIT 1",
        )?
        .query_row(params![lib.as_str(), hash.as_str()], |r| r.get(0))
        .optional()?)
}

/// Those of `ids` that are assets of the library in the trash, in the order
/// given, without repeats.
pub fn trashed_among(conn: &Connection, lib: &LibraryId, ids: &[String]) -> Result<Vec<String>> {
    let mut stmt =
        conn.prepare_cached("SELECT 1 FROM asset WHERE asset_id = ?1 AND library_id = ?2 AND trashed_at IS NOT NULL")?;
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        if !out.contains(id) && stmt.exists(params![id, lib.as_str()])? {
            out.push(id.clone());
        }
    }
    Ok(out)
}

/// The content a row of the library names at this locator.
pub fn blob_at(conn: &Connection, lib: &LibraryId, locator: &Locator) -> Result<Option<ContentHash>> {
    let hash: Option<String> = conn
        .prepare_cached("SELECT content_hash FROM blob WHERE library_id = ?1 AND locator = ?2 LIMIT 1")?
        .query_row(params![lib.as_str(), locator.as_str()], |r| r.get(0))
        .optional()?;
    let bad = |e: fotela_protocol::IdError| IndexError::Other(e.to_string());
    hash.map(|h| ContentHash::parse(&h).map_err(bad)).transpose()
}

/// What is needed to read a blob of an asset, the primary one unless asked
/// otherwise, and turn it upright.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrimaryBlob {
    /// The asset the blob belongs to, after merge aliases are followed.
    pub asset_id: String,
    pub library_id: LibraryId,
    pub content_hash: ContentHash,
    pub locator: Locator,
    pub mime: String,
    pub size: u64,
    pub orientation: Option<u32>,
    /// Pixel size as stored in the file, when its metadata gave one.
    pub dimensions: Option<(u32, u32)>,
    /// The file name the original had when it was imported, if recorded.
    pub original_name: Option<String>,
    /// Length of a video in milliseconds, if recorded.
    pub duration_ms: Option<u64>,
}

pub fn primary_blob(conn: &Connection, asset_id: &str) -> Result<Option<PrimaryBlob>> {
    PrimaryBlob::with_role(conn, asset_id, role::PRIMARY)
}

/// The asset `asset_id` was merged into, followed until an id that is not an
/// alias; at most 8 steps, so a cycle in bad data ends.
fn resolve_alias(conn: &Connection, asset_id: &str) -> Result<Option<String>> {
    let mut id = asset_id.to_owned();
    for _ in 0..=8 {
        let next: Option<String> = conn
            .prepare_cached("SELECT asset_id FROM asset_alias WHERE alias_id = ?1")?
            .query_row([&id], |r| r.get(0))
            .optional()?;
        match next {
            Some(n) => id = n,
            None => return Ok(Some(id)),
        }
    }
    Ok(None)
}

/// The library of `asset_id`, after merge aliases are followed. `None` when there is no such
/// asset or the id is not well formed (any string is accepted and simply not found).
/// An asset in the trash still has a library.
pub fn asset_library(conn: &Connection, asset_id: &str) -> Result<Option<LibraryId>> {
    let Some(asset_id) = resolve_alias(conn, asset_id)? else {
        return Ok(None);
    };
    let library_id: Option<String> = conn
        .prepare_cached("SELECT library_id FROM asset WHERE asset_id = ?1")?
        .query_row([&asset_id], |r| r.get(0))
        .optional()?;
    let bad = |e: fotela_protocol::IdError| IndexError::Other(e.to_string());
    library_id.map(|l| LibraryId::parse(&l).map_err(bad)).transpose()
}

impl PrimaryBlob {
    /// The blob of `asset_id` with this role, with what is needed to read it.
    /// Follows merge aliases. `None` when there is no such asset, it is in
    /// the trash, or it has no blob of that role.
    pub fn with_role(conn: &Connection, asset_id: &str, role: &str) -> Result<Option<PrimaryBlob>> {
        let Some(asset_id) = resolve_alias(conn, asset_id)? else {
            return Ok(None);
        };
        Self::read(conn, &asset_id, role, false)
    }

    /// The primary blob of `asset_id`, only when that asset is in the trash.
    /// Follows merge aliases. `None` when there is no such asset or it is not in the trash.
    pub fn in_trash(conn: &Connection, asset_id: &str) -> Result<Option<PrimaryBlob>> {
        let Some(asset_id) = resolve_alias(conn, asset_id)? else {
            return Ok(None);
        };
        Self::read(conn, &asset_id, role::PRIMARY, true)
    }

    fn read(conn: &Connection, asset_id: &str, role: &str, trashed: bool) -> Result<Option<PrimaryBlob>> {
        let row = conn
            .prepare_cached(
                "SELECT a.library_id, b.content_hash, b.locator, b.mime, b.size, a.orientation, a.width, a.height,
                    b.original_name, a.duration_ms
             FROM asset a JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?2
             WHERE a.asset_id = ?1 AND (a.trashed_at IS NOT NULL) = ?3",
            )?
            .query_row(params![asset_id, role, trashed], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                    r.get::<_, Option<i64>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, Option<i64>>(9)?,
                ))
            })
            .optional()?;
        let Some((library_id, hash, locator, mime, size, orientation, width, height, original_name, duration_ms)) = row else {
            return Ok(None);
        };
        let bad = |e: fotela_protocol::IdError| IndexError::Other(e.to_string());
        Ok(Some(PrimaryBlob {
            asset_id: asset_id.to_owned(),
            library_id: LibraryId::parse(&library_id).map_err(bad)?,
            content_hash: ContentHash::parse(&hash).map_err(bad)?,
            locator: Locator::from_raw(locator),
            mime,
            size: size as u64,
            orientation: orientation.and_then(|o| u32::try_from(o).ok()),
            dimensions: match (width.map(u32::try_from), height.map(u32::try_from)) {
                (Some(Ok(w)), Some(Ok(h))) => Some((w, h)),
                _ => None,
            },
            original_name,
            duration_ms: duration_ms.map(|d| d as u64),
        }))
    }
}

/// A library's primary file with this imported name and size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedBlob {
    pub asset_id: String,
    pub content_hash: ContentHash,
}

/// Primary blobs of assets of `lib` that are not in the trash, whose
/// `original_name` is exactly `name` and whose size is `size`. Ordered by
/// asset id.
pub fn primary_blobs_named(conn: &Connection, lib: &LibraryId, name: &str, size: u64) -> Result<Vec<NamedBlob>> {
    let mut stmt = conn.prepare_cached(
        "SELECT b.asset_id, b.content_hash
         FROM blob b JOIN asset a ON a.asset_id = b.asset_id
         WHERE a.library_id = ?1 AND a.trashed_at IS NULL AND b.role = ?2
           AND b.original_name = ?3 AND b.size = ?4
         ORDER BY b.asset_id",
    )?;
    let rows = stmt
        .query_map(params![lib.as_str(), role::PRIMARY, name, size as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(asset_id, hash)| {
            Ok(NamedBlob {
                asset_id,
                content_hash: ContentHash::parse(&hash).map_err(|e| IndexError::Other(e.to_string()))?,
            })
        })
        .collect()
}

/// A file of a library with this imported name and size, whatever its role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedFile {
    pub asset_id: String,
    pub content_hash: ContentHash,
    /// Its asset is in the trash.
    pub trashed: bool,
}

/// Blobs of `lib` of any role, in the trash or not, whose `original_name` is
/// exactly `name` and whose size is `size`. Ordered by asset id, then hash.
pub fn blobs_named(conn: &Connection, lib: &LibraryId, name: &str, size: u64) -> Result<Vec<NamedFile>> {
    let mut stmt = conn.prepare_cached(
        "SELECT b.asset_id, b.content_hash, a.trashed_at IS NOT NULL
         FROM blob b JOIN asset a ON a.asset_id = b.asset_id
         WHERE b.library_id = ?1 AND b.original_name = ?2 AND b.size = ?3
         ORDER BY b.asset_id, b.content_hash",
    )?;
    let rows = stmt
        .query_map(params![lib.as_str(), name, size as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(asset_id, hash, trashed)| {
            Ok(NamedFile {
                asset_id,
                content_hash: ContentHash::parse(&hash).map_err(|e| IndexError::Other(e.to_string()))?,
                trashed,
            })
        })
        .collect()
}

/// Whether the asset is in the album.
pub fn in_album(conn: &Connection, album_id: &str, asset_id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM album_asset WHERE album_id = ?1 AND asset_id = ?2")?
        .exists([album_id, asset_id])?)
}

/// What an asset has now, as far as filling in what another service knows needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct AssetValues {
    /// Effective capture time and offset (`asset.captured_local`, `asset.captured_offset`).
    pub captured_local: Option<String>,
    pub captured_offset: Option<i32>,
    /// The `local` of the EXIF layer of `captured`, if the file had one.
    pub exif_captured_local: Option<String>,
    /// Effective description; an empty string counts as none.
    pub description: Option<String>,
    /// Whether the asset has a place (`asset.lat` is not null).
    pub has_place: bool,
    pub favorite: bool,
    /// 1 to 5; `None` when not rated.
    pub rating: Option<u8>,
    /// Case-folded names of the asset's tags, sorted.
    pub tags: Vec<String>,
}

/// `None` for an asset that does not exist. Trashed assets are answered too
/// (callers decide).
pub fn asset_values(conn: &Connection, asset_id: &str) -> Result<Option<AssetValues>> {
    let row = conn
        .prepare_cached(
            "SELECT captured_local, captured_offset, description, lat IS NOT NULL, favorite, rating
             FROM asset WHERE asset_id = ?1",
        )?
        .query_row([asset_id], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, bool>(3)?,
                r.get::<_, bool>(4)?,
                r.get::<_, Option<u8>>(5)?,
            ))
        })
        .optional()?;
    let Some((captured_local, captured_offset, description, has_place, favorite, rating)) = row else {
        return Ok(None);
    };
    let exif: Option<String> = conn
        .prepare_cached("SELECT value FROM asset_field WHERE asset_id = ?1 AND name = 'captured' AND source = ?2")?
        .query_row(params![asset_id, crate::source::EXIF], |r| r.get(0))
        .optional()?;
    let exif_captured_local = exif
        .and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok())
        .and_then(|v| v.get("local").and_then(|l| l.as_str()).map(str::to_owned));
    let tags = conn
        .prepare_cached(
            "SELECT t.fold FROM asset_tag x JOIN tag t ON t.tag_id = x.tag_id
             WHERE x.asset_id = ?1 ORDER BY t.fold",
        )?
        .query_map([asset_id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Some(AssetValues {
        captured_local,
        captured_offset: captured_offset.and_then(|o| i32::try_from(o).ok()),
        exif_captured_local,
        description: description.filter(|d| !d.is_empty()),
        has_place,
        favorite,
        rating,
        tags,
    }))
}

/// An asset of `lib`, not in the trash, that carries the tag whose folded
/// name is `fold`, with its effective capture time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaggedAsset {
    pub asset_id: String,
    pub captured_local: Option<String>,
    pub captured_offset: Option<i32>,
}

/// Ordered by asset id.
pub fn assets_tagged(conn: &Connection, lib: &LibraryId, fold: &str) -> Result<Vec<TaggedAsset>> {
    let mut stmt = conn.prepare_cached(
        "SELECT a.asset_id, a.captured_local, a.captured_offset
         FROM asset_tag x JOIN tag t ON t.tag_id = x.tag_id JOIN asset a ON a.asset_id = x.asset_id
         WHERE t.library_id = ?1 AND t.fold = ?2 AND a.library_id = ?1 AND a.trashed_at IS NULL AND a.waiting = 0
         ORDER BY a.asset_id",
    )?;
    let rows = stmt
        .query_map(params![lib.as_str(), fold], |r| {
            Ok(TaggedAsset {
                asset_id: r.get(0)?,
                captured_local: r.get(1)?,
                captured_offset: r.get::<_, Option<i64>>(2)?.and_then(|o| i32::try_from(o).ok()),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Whether the asset carries the tag whose folded form is `fold`.
pub fn asset_has_tag(conn: &Connection, asset_id: &str, fold: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM asset_tag JOIN tag USING (tag_id) WHERE asset_tag.asset_id = ?1 AND tag.fold = ?2")?
        .exists(params![asset_id, fold])?)
}

/// The content hashes of a library that were purged, in order: what its
/// export of `purged` holds.
pub fn purged_hashes(conn: &Connection, lib: &LibraryId) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached("SELECT content_hash FROM purged WHERE library_id = ?1 ORDER BY content_hash")?;
    let rows = stmt
        .query_map(params![lib.as_str()], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The same with how many times each was purged.
pub fn purges(conn: &Connection, lib: &LibraryId) -> Result<Vec<(String, u32)>> {
    let mut stmt = conn.prepare_cached("SELECT content_hash, times FROM purged WHERE library_id = ?1")?;
    let rows = stmt
        .query_map(params![lib.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// What a collection read is about; exactly one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Collection {
    /// An `album_id`.
    Album(String),
    /// The tag as a person wrote it; matched case-folded.
    Tag(String),
    Favorite,
    Undated,
    /// A `person_id`: the photos with a face assigned to that person. A
    /// merged person's id stands for the person it was merged into.
    Person(String),
}

/// Position of one asset in a collection; the next page starts after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollectionCursor {
    Dated { captured_local: String, asset_id: String },
    Undated { sort_ts: i64, asset_id: String },
}

/// Must stay equal to `fold_tag` in `apply.rs`, which is private.
fn fold(name: &str) -> String {
    name.trim().to_lowercase()
}

const COLLECTION_DATED_SQL: &str = "SELECT {ROW}
     FROM asset a {INDEX} JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?PRIMARY
     WHERE a.library_id = ?1 AND a.trashed_at IS NULL AND a.waiting = 0 AND a.captured_local IS NOT NULL
       AND {FILTER}
       AND a.captured_local <= ?5 AND (a.captured_local < ?5 OR a.asset_id > ?6)
     ORDER BY a.captured_local DESC, a.asset_id
     LIMIT ?7";

const COLLECTION_UNDATED_SQL: &str = "SELECT {ROW}
     FROM asset a {INDEX} JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?PRIMARY
     WHERE a.library_id = ?1 AND a.trashed_at IS NULL AND a.waiting = 0 AND a.captured_local IS NULL
       AND {FILTER}
       AND a.sort_ts <= ?5 AND (a.sort_ts < ?5 OR a.asset_id > ?6)
     ORDER BY a.sort_ts DESC, a.asset_id
     LIMIT ?7";

/// The filter of a collection and the value bound as `?4` (unused when empty).
/// The index a collection is read by. Without statistics SQLite picks `asset_local` for the favourites,
/// which walks every asset of the library; the partial `asset_favorite` holds only the favourites.
fn index_of(which: &Collection) -> &'static str {
    match which {
        Collection::Favorite => "INDEXED BY asset_favorite",
        _ => "",
    }
}

fn filter_of(which: &Collection) -> (&'static str, String) {
    match which {
        Collection::Album(id) => (
            "a.asset_id IN (SELECT asset_id FROM album_asset WHERE album_id = ?4)",
            id.clone(),
        ),
        Collection::Tag(name) => (
            "a.asset_id IN (SELECT x.asset_id FROM asset_tag x JOIN tag t ON t.tag_id = x.tag_id
                            WHERE t.library_id = ?1 AND t.fold = ?4)",
            fold(name),
        ),
        Collection::Favorite => ("a.favorite = 1", String::new()),
        Collection::Undated => ("1", String::new()),
        Collection::Person(id) => (
            "a.asset_id IN (SELECT asset_id FROM face_person
                            WHERE person_id = coalesce((SELECT to_id FROM person_alias WHERE from_id = ?4), ?4))",
            id.clone(),
        ),
    }
}

/// One page of a collection: the dated assets, `(captured_local DESC,
/// asset_id ASC)`, then the undated, `(sort_ts DESC, asset_id ASC)`, without
/// trashed assets. A page may end among the dated and the next begin among
/// the undated.
pub fn collection(
    conn: &Connection,
    lib: &LibraryId,
    which: &Collection,
    after: Option<&CollectionCursor>,
    limit: u32,
) -> Result<Vec<TimelineRow>> {
    let (filter, value) = filter_of(which);
    let mut out: Vec<TimelineRow> = Vec::new();
    let skip_dated = matches!(which, Collection::Undated) || matches!(after, Some(CollectionCursor::Undated { .. }));
    if !skip_dated {
        let (local, id) = match after {
            Some(CollectionCursor::Dated {
                captured_local,
                asset_id,
            }) => (captured_local.as_str(), asset_id.as_str()),
            // Before every row: '~' sorts after every digit.
            _ => ("~", ""),
        };
        let sql = with_row_columns(
            &COLLECTION_DATED_SQL
                .replace("{FILTER}", filter)
                .replace("{INDEX}", index_of(which)),
            2,
            3,
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        out = stmt
            .query_map(
                params![lib.as_str(), role::PRIMARY, role::LIVE_VIDEO, value, local, id, limit],
                row_of,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
    }
    let remaining = limit as usize - out.len();
    if remaining > 0 {
        let (ts, id) = match after {
            Some(CollectionCursor::Undated { sort_ts, asset_id }) => (*sort_ts, asset_id.as_str()),
            // Before every possible row.
            _ => (i64::MAX, ""),
        };
        let sql = with_row_columns(
            &COLLECTION_UNDATED_SQL
                .replace("{FILTER}", filter)
                .replace("{INDEX}", index_of(which)),
            2,
            3,
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt
            .query_map(
                params![lib.as_str(), role::PRIMARY, role::LIVE_VIDEO, value, ts, id, remaining as i64],
                row_of,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out.extend(rows);
    }
    Ok(out)
}

/// The rows of `ids` in `lib`, in the order given: those not in the trash
/// and not waiting, as a timeline shows them (the answer of a search, whose
/// order is its own). An id that is not such an asset of `lib` is left out.
pub fn rows_of(conn: &Connection, lib: &LibraryId, ids: &[String]) -> Result<Vec<TimelineRow>> {
    let sql = with_row_columns(
        "SELECT {ROW}
         FROM asset a JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?PRIMARY
         WHERE a.asset_id = ?1 AND a.library_id = ?4 AND a.trashed_at IS NULL AND a.waiting = 0",
        2,
        3,
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let row = stmt
            .query_row(params![id, role::PRIMARY, role::LIVE_VIDEO, lib.as_str()], row_of)
            .optional()?;
        out.extend(row);
    }
    Ok(out)
}

/// Every asset id of the collection, in the same order: the queries of
/// `collection` reading only the id, so a select-all of a large collection
/// builds no rows.
pub fn collection_ids(conn: &Connection, lib: &LibraryId, which: &Collection) -> Result<Vec<String>> {
    let (filter, value) = filter_of(which);
    let mut out: Vec<String> = Vec::new();
    let halves: &[(&str, &dyn rusqlite::ToSql, &dyn rusqlite::ToSql)] =
        &[(COLLECTION_DATED_SQL, &"~", &""), (COLLECTION_UNDATED_SQL, &i64::MAX, &"")];
    for (i, (sql, from, id)) in halves.iter().enumerate() {
        if i == 0 && matches!(which, Collection::Undated) {
            continue;
        }
        let sql = sql
            .replace("{ROW}", "a.asset_id")
            .replace("{FILTER}", filter)
            .replace("{INDEX}", index_of(which))
            .replace("?PRIMARY", "?2");
        let mut stmt = conn.prepare_cached(&sql)?;
        let ids = stmt
            .query_map(
                params![lib.as_str(), role::PRIMARY, Option::<i64>::None, value, from, id, i64::MAX],
                |r| r.get::<_, String>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out.extend(ids);
    }
    Ok(out)
}

/// One page of a person's photos by how sure it is that they are theirs: [`crate::person_unsure_first`].
/// A photo's rank is its match's similarity, and for one somebody named more than any.
pub(crate) fn person_by_rank(
    conn: &Connection,
    lib: &LibraryId,
    person_id: &str,
    rank: i64,
    asset_id: &str,
    limit: u32,
) -> Result<Vec<(TimelineRow, crate::UnsureCursor)>> {
    let sql = with_row_columns(
        "SELECT {ROW}, f.rank
         FROM (SELECT asset_id, max(coalesce(similarity, 2000000)) AS rank FROM face_person
               WHERE person_id = coalesce((SELECT to_id FROM person_alias WHERE from_id = ?4), ?4)
               GROUP BY asset_id) f
         JOIN asset a ON a.asset_id = f.asset_id
         JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?PRIMARY
         WHERE a.library_id = ?1 AND a.trashed_at IS NULL AND a.waiting = 0
           AND (f.rank > ?5 OR (f.rank = ?5 AND a.asset_id > ?6))
         ORDER BY f.rank, a.asset_id
         LIMIT ?7",
        2,
        3,
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt
        .query_map(
            params![
                lib.as_str(),
                role::PRIMARY,
                role::LIVE_VIDEO,
                person_id,
                rank,
                asset_id,
                limit
            ],
            |r| {
                let row = row_of(r)?;
                let cursor = crate::UnsureCursor {
                    rank: r.get(ROW_WIDTH)?,
                    asset_id: row.asset_id.clone(),
                };
                Ok((row, cursor))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Whether the library has this person, or had one by that id that was merged into one it has.
pub fn has_person(conn: &Connection, lib: &LibraryId, person_id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached(
            "SELECT 1 FROM person WHERE library_id = ?2
               AND person_id = coalesce((SELECT to_id FROM person_alias WHERE from_id = ?1), ?1)",
        )?
        .exists(params![person_id, lib.as_str()])?)
}

/// Each person's largest assigned face on an asset not in the trash, by
/// person id; a person with no such face is not listed.
pub fn person_covers(conn: &Connection, lib: &LibraryId) -> Result<Vec<(String, FaceRef)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT d.person_id, d.asset_id, d.x, d.y, d.w, d.h
         FROM face_decision d JOIN asset a ON a.asset_id = d.asset_id
         WHERE a.library_id = ?1 AND a.trashed_at IS NULL AND a.waiting = 0 AND d.verdict = 'assign'
         ORDER BY d.person_id, d.w * d.h DESC, d.asset_id, d.x, d.y",
    )?;
    let mut rows = stmt.query([lib.as_str()])?;
    let mut out: Vec<(String, FaceRef)> = Vec::new();
    while let Some(r) = rows.next()? {
        let person: String = r.get(0)?;
        if out.last().is_some_and(|(p, _)| *p == person) {
            continue;
        }
        let face = face_ref(r.get(1)?, [r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?])?;
        out.push((person, face));
    }
    Ok(out)
}

/// Whether the library has this album.
pub fn has_album(conn: &Connection, lib: &LibraryId, album_id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM album WHERE album_id = ?1 AND library_id = ?2")?
        .exists(params![album_id, lib.as_str()])?)
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlbumRow {
    pub album_id: String,
    pub title: String,
    /// Assets not in the trash.
    pub count: u64,
    /// The album's first asset in collection order, if it has one.
    pub cover: Option<TimelineRow>,
    /// Whether the album is shown to the accounts in `people` (`album.share`).
    pub shared: bool,
    /// The account ids named on the album (`album.grant`), sorted; kept while `shared` is off.
    pub people: Vec<String>,
    /// The group ids named on the album (`album.grant_group`), sorted; kept while `shared` is off.
    pub groups: Vec<String>,
    /// The `ts` of the last record that changed the album.
    pub changed_at: Option<String>,
    /// That record's actor.
    pub changed_by: Option<String>,
}

/// One album as `albums` lists it, once its `album` row is known.
fn album_row(
    conn: &Connection,
    lib: &LibraryId,
    (album_id, title, shared, changed_at, changed_by): (String, String, bool, Option<String>, Option<String>),
) -> Result<AlbumRow> {
    let count: i64 = conn
        .prepare_cached(
            "SELECT count(*) FROM album_asset x
             JOIN asset a ON a.asset_id = x.asset_id
             JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?3
             WHERE x.album_id = ?1 AND a.library_id = ?2 AND a.trashed_at IS NULL AND a.waiting = 0",
        )?
        .query_row(params![album_id, lib.as_str(), role::PRIMARY], |r| r.get(0))?;
    let cover = collection(conn, lib, &Collection::Album(album_id.clone()), None, 1)?
        .into_iter()
        .next();
    let grantees = |kind: &str| -> Result<Vec<String>> {
        Ok(conn
            .prepare_cached("SELECT grantee FROM album_grant WHERE album_id = ?1 AND kind = ?2 ORDER BY grantee")?
            .query_map([album_id.as_str(), kind], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?)
    };
    let people = grantees("account")?;
    let groups = grantees("group")?;
    Ok(AlbumRow {
        album_id,
        title,
        count: count as u64,
        cover,
        shared,
        people,
        groups,
        changed_at,
        changed_by,
    })
}

type AlbumColumns = (String, String, bool, Option<String>, Option<String>);

const ALBUM_COLUMNS: &str = "album_id, title, shared, changed_at, changed_by";

fn album_columns(r: &rusqlite::Row<'_>) -> rusqlite::Result<AlbumColumns> {
    Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0, r.get(3)?, r.get(4)?))
}

/// By title case-folded (Rust `to_lowercase`), then album_id.
fn by_title(a: &AlbumColumns, b: &AlbumColumns) -> std::cmp::Ordering {
    a.1.to_lowercase().cmp(&b.1.to_lowercase()).then_with(|| a.0.cmp(&b.0))
}

fn library_id(text: String) -> Result<LibraryId> {
    LibraryId::parse(&text).map_err(|e| IndexError::Other(e.to_string()))
}

/// The library's albums, ordered by title case-folded (Rust `to_lowercase`),
/// then album_id.
pub fn albums(conn: &Connection, lib: &LibraryId) -> Result<Vec<AlbumRow>> {
    let mut found: Vec<AlbumColumns> = conn
        .prepare_cached(&format!("SELECT {ALBUM_COLUMNS} FROM album WHERE library_id = ?1"))?
        .query_map(params![lib.as_str()], album_columns)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    found.sort_by(by_title);
    found.into_iter().map(|columns| album_row(conn, lib, columns)).collect()
}

/// One album by id, whichever library holds it.
pub fn album_by_id(conn: &Connection, album_id: &str) -> Result<Option<(LibraryId, AlbumRow)>> {
    let found = conn
        .prepare_cached(&format!("SELECT library_id, {ALBUM_COLUMNS} FROM album WHERE album_id = ?1"))?
        .query_row([album_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                (r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0, r.get(4)?, r.get(5)?),
            ))
        })
        .optional()?;
    let Some((lib, columns)) = found else {
        return Ok(None);
    };
    let lib = library_id(lib)?;
    let row = album_row(conn, &lib, columns)?;
    Ok(Some((lib, row)))
}

/// The library of an album, if there is such an album.
pub fn album_library(conn: &Connection, album_id: &str) -> Result<Option<LibraryId>> {
    conn.prepare_cached("SELECT library_id FROM album WHERE album_id = ?1")?
        .query_row([album_id], |r| r.get::<_, String>(0))
        .optional()?
        .map(library_id)
        .transpose()
}

/// Whether a grant `g` shows its album to `:account`, a member of the groups `:groups` (a JSON
/// array of group ids): it names the account or one of the groups, and the account has not left
/// the album.
const APPLIES: &str = "((g.kind = 'account' AND g.grantee = :account)
     OR (g.kind = 'group' AND g.grantee IN (SELECT value FROM json_each(:groups))))
    AND NOT EXISTS (SELECT 1 FROM album_left l WHERE l.album_id = g.album_id AND l.account_id = :account)";

fn groups_json(groups: &[String]) -> String {
    serde_json::to_string(groups).expect("a list of strings serialises")
}

/// The albums shown to an account: sharing on and the account named. Every
/// library's, by title case-folded, then album_id.
pub fn shown_albums(conn: &Connection, account_id: &str) -> Result<Vec<(LibraryId, AlbumRow)>> {
    Ok(shown_albums_to(conn, account_id, &[])?
        .into_iter()
        .map(|(lib, row, _)| (lib, row))
        .collect())
}

/// The albums shown to an account in `groups`: sharing on, the account or one of its groups
/// named, and not left. Every library's, by title case-folded, then album_id; with each the time
/// it became shown to the account: the later of when its sharing was last turned on and when the
/// first grant that shows it was given.
pub fn shown_albums_to(
    conn: &Connection,
    account_id: &str,
    groups: &[String],
) -> Result<Vec<(LibraryId, AlbumRow, Option<String>)>> {
    let mut found: Vec<(String, AlbumColumns, Option<String>)> = conn
        .prepare_cached(&format!(
            "SELECT a.library_id, a.album_id, a.title, a.shared, a.changed_at, a.changed_by, a.shared_at, min(g.granted_at)
             FROM album_grant g JOIN album a USING (album_id)
             WHERE a.shared = 1 AND {APPLIES}
             GROUP BY a.album_id"
        ))?
        .query_map(
            rusqlite::named_params! {":account": account_id, ":groups": groups_json(groups)},
            |r| {
                let shared_at: Option<String> = r.get(6)?;
                let granted_at: Option<String> = r.get(7)?;
                Ok((
                    r.get::<_, String>(0)?,
                    (r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0, r.get(4)?, r.get(5)?),
                    shared_at.max(granted_at),
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    found.sort_by(|a, b| by_title(&a.1, &b.1));
    found
        .into_iter()
        .map(|(lib, columns, since)| {
            let lib = library_id(lib)?;
            let row = album_row(conn, &lib, columns)?;
            Ok((lib, row, since))
        })
        .collect()
}

/// Whether the album is shown to the account: sharing on and the account named.
pub fn album_shown(conn: &Connection, album_id: &str, account_id: &str) -> Result<bool> {
    album_shown_to(conn, album_id, account_id, &[])
}

/// Whether the album is shown to the account in `groups`.
pub fn album_shown_to(conn: &Connection, album_id: &str, account_id: &str, groups: &[String]) -> Result<bool> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT 1 FROM album_grant g JOIN album a USING (album_id)
             WHERE g.album_id = :album AND a.shared = 1 AND {APPLIES}"
        ))?
        .exists(rusqlite::named_params! {":album": album_id, ":account": account_id, ":groups": groups_json(groups)})?)
}

/// The albums shown to the account that hold the asset, sorted; empty when the
/// asset is in the trash. A merged asset's old id answers for the asset it was
/// merged into.
pub fn albums_shown_holding(conn: &Connection, asset_id: &str, account_id: &str) -> Result<Vec<String>> {
    albums_shown_holding_to(conn, asset_id, account_id, &[])
}

/// As [`albums_shown_holding`], for an account in `groups`.
pub fn albums_shown_holding_to(conn: &Connection, asset_id: &str, account_id: &str, groups: &[String]) -> Result<Vec<String>> {
    let Some(lib) = asset_library(conn, asset_id)? else {
        return Ok(Vec::new());
    };
    let asset_id = crate::resolve_alias(conn, &lib, asset_id)?;
    Ok(conn
        .prepare_cached(&format!(
            "SELECT DISTINCT m.album_id FROM album_asset m
             JOIN album a ON a.album_id = m.album_id
             JOIN album_grant g ON g.album_id = m.album_id
             JOIN asset s ON s.asset_id = m.asset_id
             WHERE m.asset_id = :asset AND a.shared = 1 AND s.trashed_at IS NULL AND s.waiting = 0 AND {APPLIES}
             ORDER BY m.album_id"
        ))?
        .query_map(
            rusqlite::named_params! {":asset": asset_id.as_str(), ":account": account_id, ":groups": groups_json(groups)},
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<Vec<String>>>()?)
}

/// Whether the asset is shown to the account: not in the trash, and in an
/// album shown to it.
pub fn asset_shown(conn: &Connection, asset_id: &str, account_id: &str) -> Result<bool> {
    asset_shown_to(conn, asset_id, account_id, &[])
}

/// As [`asset_shown`], for an account in `groups`.
pub fn asset_shown_to(conn: &Connection, asset_id: &str, account_id: &str, groups: &[String]) -> Result<bool> {
    Ok(!albums_shown_holding_to(conn, asset_id, account_id, groups)?.is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagCount {
    pub name: String,
    pub count: u64,
}

/// Tags carried by at least one asset of the library that is not trashed,
/// with how many, ordered by the folded name.
pub fn tags(conn: &Connection, lib: &LibraryId) -> Result<Vec<TagCount>> {
    let mut stmt = conn.prepare_cached(
        "SELECT t.name, count(*)
         FROM tag t JOIN asset_tag x ON x.tag_id = t.tag_id JOIN asset a ON a.asset_id = x.asset_id
         WHERE t.library_id = ?1 AND a.library_id = ?1 AND a.trashed_at IS NULL AND a.waiting = 0
         GROUP BY t.tag_id
         ORDER BY t.fold",
    )?;
    let rows = stmt
        .query_map(params![lib.as_str()], |r| {
            Ok(TagCount {
                name: r.get(0)?,
                count: r.get::<_, i64>(1)? as u64,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonRow {
    pub person_id: String,
    pub name: String,
    /// The person's faces on assets not in the trash, named by someone or matched.
    pub faces: u64,
    /// The family member the person is (`person.link`).
    pub member_id: Option<String>,
}

/// The library's people, by name case-folded (Rust `to_lowercase`), then person_id.
pub fn persons(conn: &Connection, lib: &LibraryId) -> Result<Vec<PersonRow>> {
    let mut found = conn
        .prepare_cached(
            "SELECT p.person_id, p.name,
                    (SELECT count(*) FROM face_person d JOIN asset a USING (asset_id)
                     WHERE d.person_id = p.person_id AND a.trashed_at IS NULL AND a.waiting = 0),
                    p.member_id
             FROM person p WHERE p.library_id = ?1",
        )?
        .query_map([lib.as_str()], |r| {
            Ok(PersonRow {
                person_id: r.get(0)?,
                name: r.get(1)?,
                faces: r.get::<_, i64>(2)? as u64,
                member_id: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    found.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.person_id.cmp(&b.person_id))
    });
    Ok(found)
}

/// A collect link as the index knows it (`album.collect`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectRow {
    pub link_id: String,
    pub library_id: LibraryId,
    pub album_id: String,
    /// RFC 3339; `None`: never.
    pub ends: Option<String>,
    pub on: bool,
    pub review: bool,
    pub guests_see: bool,
    pub removed: bool,
    pub changed_at: String,
    pub changed_by: String,
}

const COLLECT_COLUMNS: &str = "link_id, library_id, album_id, ends, on_, review, guests_see, removed, changed_at, changed_by";

fn collect_row(r: &rusqlite::Row) -> rusqlite::Result<CollectRow> {
    let library: String = r.get(1)?;
    Ok(CollectRow {
        link_id: r.get(0)?,
        library_id: LibraryId::parse(&library)
            .map_err(|e| rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(e)))?,
        album_id: r.get(2)?,
        ends: r.get(3)?,
        on: r.get(4)?,
        review: r.get(5)?,
        guests_see: r.get(6)?,
        removed: r.get(7)?,
        changed_at: r.get(8)?,
        changed_by: r.get(9)?,
    })
}

/// The collect link `link_id`, removed or not.
pub fn collect_link(conn: &Connection, link_id: &str) -> Result<Option<CollectRow>> {
    Ok(conn
        .prepare_cached(&format!("SELECT {COLLECT_COLUMNS} FROM album_collect WHERE link_id = ?1"))?
        .query_row([link_id], collect_row)
        .optional()?)
}

/// The album's collect link that is not removed, if it has one.
pub fn album_collect_link(conn: &Connection, album_id: &str) -> Result<Option<CollectRow>> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT {COLLECT_COLUMNS} FROM album_collect WHERE album_id = ?1 AND removed = 0"
        ))?
        .query_row([album_id], collect_row)
        .optional()?)
}

/// A file that came through a collect link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestAsset {
    pub asset_id: String,
    pub guest_name: String,
    pub imported_at: String,
    pub waiting: bool,
    /// The primary file's, for the thumbnail's version.
    pub mime: String,
    pub content_hash: String,
    pub orientation: Option<u32>,
}

fn guest_asset(r: &rusqlite::Row<'_>) -> rusqlite::Result<GuestAsset> {
    Ok(GuestAsset {
        asset_id: r.get(0)?,
        guest_name: r.get(1)?,
        imported_at: r.get(2)?,
        waiting: r.get(3)?,
        mime: r.get(4)?,
        content_hash: r.get(5)?,
        orientation: small(r, 6)?,
    })
}

/// The files of the album's collect links that wait for a writer, not in the trash, oldest first.
pub fn waiting_in_album(conn: &Connection, lib: &LibraryId, album_id: &str) -> Result<Vec<GuestAsset>> {
    Ok(conn
        .prepare_cached(
            "SELECT a.asset_id, a.guest_name, a.imported_at, a.waiting, b.mime, b.content_hash, a.orientation
             FROM asset a
             JOIN album_collect c ON c.link_id = a.guest_link
             JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?3
             WHERE a.library_id = ?1 AND c.album_id = ?2 AND a.waiting = 1 AND a.trashed_at IS NULL
             ORDER BY a.imported_at, a.asset_id",
        )?
        .query_map(params![lib.as_str(), album_id, role::PRIMARY], guest_asset)?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

/// What one guest added through one link, not in the trash, oldest first.
pub fn guest_assets(conn: &Connection, link_id: &str, guest_id: &str) -> Result<Vec<GuestAsset>> {
    Ok(conn
        .prepare_cached(
            "SELECT a.asset_id, a.guest_name, a.imported_at, a.waiting, b.mime, b.content_hash, a.orientation
             FROM asset a JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?3
             WHERE a.guest_link = ?1 AND a.guest_id = ?2 AND a.trashed_at IS NULL
             ORDER BY a.imported_at, a.asset_id",
        )?
        .query_map(params![link_id, guest_id, role::PRIMARY], guest_asset)?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

/// How many assets came through a link, and their bytes, the trash included.
pub fn collect_usage(conn: &Connection, link_id: &str) -> Result<(u64, u64)> {
    let (files, bytes): (i64, i64) = conn
        .prepare_cached(
            "SELECT count(*), coalesce((SELECT sum(b.size) FROM blob b JOIN asset x ON x.asset_id = b.asset_id
                                         WHERE x.guest_link = ?1), 0)
             FROM asset WHERE guest_link = ?1",
        )?
        .query_row([link_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok((files as u64, bytes as u64))
}

/// How many files (blobs: the two halves of a Live Photo are two) came through a link, the trash
/// included: what the link's limit on files counts, as each was sent as a file of its own.
pub fn collect_file_count(conn: &Connection, link_id: &str) -> Result<u64> {
    Ok(conn
        .prepare_cached("SELECT count(*) FROM blob b JOIN asset x ON x.asset_id = b.asset_id WHERE x.guest_link = ?1")?
        .query_row([link_id], |r| r.get::<_, i64>(0))? as u64)
}

/// Whether the asset is a guest's file a writer has not let in.
pub fn asset_waiting(conn: &Connection, asset_id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM asset WHERE asset_id = ?1 AND waiting = 1")?
        .exists([asset_id])?)
}

/// The persons linked to a family member, in every library: `(library id, person id)`,
/// by library id, then person id.
pub fn persons_of_member(conn: &Connection, member_id: &str) -> Result<Vec<(String, String)>> {
    Ok(conn
        .prepare_cached("SELECT library_id, person_id FROM person WHERE member_id = ?1 ORDER BY library_id, person_id")?
        .query_map([member_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

/// The family members linked to a person of the library, each once, sorted.
pub fn members_of_library(conn: &Connection, lib: &LibraryId) -> Result<Vec<String>> {
    Ok(conn
        .prepare_cached(
            "SELECT DISTINCT member_id FROM person WHERE library_id = ?1 AND member_id IS NOT NULL ORDER BY member_id",
        )?
        .query_map([lib.as_str()], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

/// What a person decided about a face (`face.assign`, `face.reject`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The face is this person.
    Assign,
    /// The face is not this person.
    Reject,
}

impl Verdict {
    /// As `face_decision.verdict` holds it.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Verdict::Assign => "assign",
            Verdict::Reject => "reject",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaceDecision {
    pub face: FaceRef,
    pub person_id: String,
    pub verdict: Verdict,
}

/// The decisions about faces and the faces not to be named, each in (asset,
/// box, person) order: what clustering must keep to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FaceDecisions {
    pub decisions: Vec<FaceDecision>,
    /// `face.ignore`: not a face, or a stranger.
    pub ignored: Vec<FaceRef>,
    /// `face.skip`: asked about, and left for later.
    pub skipped: Vec<FaceRef>,
}

pub(crate) fn face_ref(asset: String, [x, y, w, h]: [i64; 4]) -> Result<FaceRef> {
    let part = |v: i64| u16::try_from(v).ok();
    let face_box = match (part(x), part(y), part(w), part(h)) {
        (Some(x), Some(y), Some(w), Some(h)) => FaceBox::new(x, y, w, h),
        _ => None,
    };
    let face_box = face_box.ok_or_else(|| IndexError::Other(format!("a face of {asset} has the box [{x}, {y}, {w}, {h}]")))?;
    Ok(FaceRef { asset, face_box })
}

/// The rows of `face_decision`, `face_ignored` and `face_skipped` that `filter`, a condition on
/// `asset_id` with the parameters `args`, lets through.
fn face_rows(conn: &Connection, filter: &str, args: &[&dyn rusqlite::ToSql], into: &mut FaceDecisions) -> Result<()> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT asset_id, x, y, w, h, person_id, verdict FROM face_decision WHERE {filter}
         ORDER BY asset_id, x, y, w, h, person_id"
    ))?;
    let mut rows = stmt.query(args)?;
    while let Some(r) = rows.next()? {
        let text: String = r.get(6)?;
        let Some(verdict) = [Verdict::Assign, Verdict::Reject].into_iter().find(|v| v.as_str() == text) else {
            return Err(IndexError::Other(format!("a face decision has the verdict {text:?}")));
        };
        into.decisions.push(FaceDecision {
            face: face_ref(r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?])?,
            person_id: r.get(5)?,
            verdict,
        });
    }
    for (table, into) in [("face_ignored", &mut into.ignored), ("face_skipped", &mut into.skipped)] {
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT asset_id, x, y, w, h FROM {table} WHERE {filter} ORDER BY asset_id, x, y, w, h"
        ))?;
        let mut rows = stmt.query(args)?;
        while let Some(r) = rows.next()? {
            into.push(face_ref(r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?])?);
        }
    }
    Ok(())
}

/// Every decision about a face, every ignored face and every skipped face of the library, on
/// assets in the trash too.
pub fn face_decisions(conn: &Connection, lib: &LibraryId) -> Result<FaceDecisions> {
    let mut out = FaceDecisions::default();
    face_rows(
        conn,
        "asset_id IN (SELECT asset_id FROM asset WHERE library_id = ?1)",
        &[&lib.as_str()],
        &mut out,
    )?;
    Ok(out)
}

/// The decisions about faces and the ignored faces of the given assets of the
/// library, by asset id. A merged asset's old id answers for the asset it was
/// merged into; an id that is no asset of the library adds nothing.
pub fn face_decisions_on(conn: &Connection, lib: &LibraryId, asset_ids: &[String]) -> Result<FaceDecisions> {
    let mut ids = std::collections::BTreeSet::new();
    for id in asset_ids {
        ids.insert(crate::resolve_alias(conn, lib, id)?);
    }
    let mut out = FaceDecisions::default();
    for id in &ids {
        face_rows(
            conn,
            "asset_id = ?1 AND asset_id IN (SELECT asset_id FROM asset WHERE library_id = ?2)",
            &[id, &lib.as_str()],
            &mut out,
        )?;
    }
    Ok(out)
}

/// A library's face settings, as its last records left them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FaceSettings {
    /// The face switch (`faces.enable`): off until a record switches it on.
    pub enabled: bool,
    /// The face model (`faces.model`) as the record wrote it, which may be
    /// one this build does not know; `None` until a record names one, which
    /// means the default model.
    pub model: Option<String>,
}

/// The library's face settings; a library that does not exist has the defaults.
pub fn face_settings(conn: &Connection, lib: &LibraryId) -> Result<FaceSettings> {
    Ok(conn
        .prepare_cached("SELECT faces, face_model FROM library WHERE library_id = ?1")?
        .query_row([lib.as_str()], |r| {
            Ok(FaceSettings {
                enabled: r.get::<_, i64>(0)? == 1,
                model: r.get(1)?,
            })
        })
        .optional()?
        .unwrap_or_default())
}

/// The photos background work looks at: the library's assets that are
/// neither in the trash nor waiting, whose primary file is an image. `a` is
/// the asset, `b` its primary blob, `?1` the library, `?2` the primary role.
macro_rules! photos {
    () => {
        "FROM asset a JOIN blob b ON b.asset_id = a.asset_id AND b.role = ?2
         WHERE a.library_id = ?1 AND a.trashed_at IS NULL AND a.waiting = 0 AND b.mime LIKE 'image/%'"
    };
}

/// A photo faces are looked for on: an asset of the library that is not in
/// the trash whose primary file is an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaceCandidate {
    pub asset_id: String,
    pub content_hash: ContentHash,
    /// The EXIF orientation the photo is turned by.
    pub orientation: Option<u32>,
    /// Its width and height in pixels as stored, before `orientation` turns it; `None` when either
    /// is not known.
    pub size: Option<(u32, u32)>,
    /// When it was taken (UTC milliseconds); `None` when that is not known.
    pub captured: Option<i64>,
}

/// The bytes of all photos of the library that background work looks at.
pub fn photo_bytes(conn: &Connection, lib: &LibraryId) -> Result<u64> {
    let sum: i64 = conn
        .prepare_cached(concat!("SELECT COALESCE(SUM(b.size), 0) ", photos!()))?
        .query_row(params![lib.as_str(), role::PRIMARY], |r| r.get(0))?;
    Ok(sum as u64)
}

/// The library's photos faces are looked for on, the newest first.
pub fn face_candidates(conn: &Connection, lib: &LibraryId) -> Result<Vec<FaceCandidate>> {
    let mut stmt = conn.prepare_cached(concat!(
        "SELECT a.asset_id, b.content_hash, a.orientation,
                    CASE WHEN a.captured_local IS NULL THEN NULL ELSE a.sort_ts END, a.width, a.height ",
        photos!(),
        " ORDER BY a.sort_ts DESC, a.asset_id"
    ))?;
    let rows = stmt
        .query_map(params![lib.as_str(), role::PRIMARY], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, Option<i64>>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let side = |v: Option<i64>| v.and_then(|v| u32::try_from(v).ok()).filter(|&v| v > 0);
    rows.into_iter()
        .map(|(asset_id, hash, orientation, captured, width, height)| {
            Ok(FaceCandidate {
                content_hash: ContentHash::parse(&hash).map_err(|e| IndexError::Other(e.to_string()))?,
                asset_id,
                orientation: orientation.and_then(|o| u32::try_from(o).ok()),
                size: side(width).zip(side(height)),
                captured,
            })
        })
        .collect()
}

/// A photo background work looks at, as it came into the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrivedPhoto {
    pub asset_id: String,
    pub content_hash: ContentHash,
    /// The EXIF orientation the photo is turned by.
    pub orientation: Option<u32>,
    pub mime: String,
    /// The bytes of its file.
    pub bytes: u64,
    /// When it came, as recorded: later ones sort after earlier ones.
    pub imported_at: String,
}

/// The library's photos, the last to arrive first, whenever they were taken.
pub fn photos_by_arrival(conn: &Connection, lib: &LibraryId) -> Result<Vec<ArrivedPhoto>> {
    let mut stmt = conn.prepare_cached(concat!(
        "SELECT a.asset_id, b.content_hash, a.orientation, b.mime, b.size, a.imported_at ",
        photos!(),
        " ORDER BY a.imported_at DESC, a.asset_id DESC"
    ))?;
    let mut rows = stmt.query(params![lib.as_str(), role::PRIMARY])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(ArrivedPhoto {
            asset_id: r.get(0)?,
            content_hash: ContentHash::parse(&r.get::<_, String>(1)?).map_err(|e| IndexError::Other(e.to_string()))?,
            orientation: r.get::<_, Option<i64>>(2)?.and_then(|o| u32::try_from(o).ok()),
            mime: r.get(3)?,
            bytes: r.get::<_, i64>(4)?.try_into().unwrap_or(0),
            imported_at: r.get(5)?,
        });
    }
    Ok(out)
}

/// What a search is narrowed to before anything is ranked: each filter that
/// is set must hold, on top of the photos background work looks at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filters {
    /// Taken on this day or later, `YYYY-MM-DD` in the photo's own time.
    pub from: Option<String>,
    /// Taken on this day or earlier, `YYYY-MM-DD` in the photo's own time.
    pub to: Option<String>,
    /// A `person_id` with a face assigned on the photo; a merged person's id
    /// stands for the person it was merged into.
    pub person: Option<String>,
    /// An `album_id` the photo is in.
    pub album: Option<String>,
    /// A tag on the photo, as a person wrote it; matched case-folded.
    pub tag: Option<String>,
    /// Only favourites.
    pub favorite: bool,
}

impl Filters {
    /// Whether no filter is set.
    pub fn is_empty(&self) -> bool {
        *self == Filters::default()
    }
}

/// A photo a search may answer with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchCandidate {
    pub asset_id: String,
    pub content_hash: ContentHash,
    /// The EXIF orientation the photo is turned by.
    pub orientation: Option<u32>,
}

/// The photos of `lib` that `filters` allow, the newest first: what a search
/// ranks, and what the search worker embeds (with no filter). A date filter
/// leaves out the photos whose date is not known.
pub fn search_candidates(conn: &Connection, lib: &LibraryId, filters: &Filters) -> Result<Vec<SearchCandidate>> {
    let mut sql = String::from(concat!("SELECT a.asset_id, b.content_hash, a.orientation ", photos!()));
    // Every value is bound, never written into the statement.
    let mut values: Vec<(&str, String)> = Vec::new();
    if let Some(from) = &filters.from {
        sql.push_str(" AND a.captured_local >= :from");
        values.push((":from", from.clone()));
    }
    if let Some(to) = &filters.to {
        // '~' sorts after every character of a time, so the whole day counts.
        sql.push_str(" AND a.captured_local < :to");
        values.push((":to", format!("{to}~")));
    }
    if let Some(person) = &filters.person {
        sql.push_str(
            " AND a.asset_id IN (SELECT asset_id FROM face_person
                 WHERE person_id = coalesce((SELECT to_id FROM person_alias WHERE from_id = :person), :person))",
        );
        values.push((":person", person.clone()));
    }
    if let Some(album) = &filters.album {
        sql.push_str(" AND a.asset_id IN (SELECT asset_id FROM album_asset WHERE album_id = :album)");
        values.push((":album", album.clone()));
    }
    if let Some(tag) = &filters.tag {
        sql.push_str(
            " AND a.asset_id IN (SELECT x.asset_id FROM asset_tag x JOIN tag t ON t.tag_id = x.tag_id
                 WHERE t.library_id = ?1 AND t.fold = :tag)",
        );
        values.push((":tag", fold(tag)));
    }
    if filters.favorite {
        sql.push_str(" AND a.favorite = 1");
    }
    sql.push_str(" ORDER BY a.sort_ts DESC, a.asset_id");
    let mut stmt = conn.prepare_cached(&sql)?;
    stmt.raw_bind_parameter(1, lib.as_str())?;
    stmt.raw_bind_parameter(2, role::PRIMARY)?;
    for (name, value) in &values {
        let index = stmt
            .parameter_index(name)?
            .ok_or_else(|| IndexError::Other(format!("no parameter {name}")))?;
        stmt.raw_bind_parameter(index, value)?;
    }
    let mut rows = stmt.raw_query();
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let hash: String = r.get(1)?;
        out.push(SearchCandidate {
            asset_id: r.get(0)?,
            content_hash: ContentHash::parse(&hash).map_err(|e| IndexError::Other(e.to_string()))?,
            orientation: r.get::<_, Option<i64>>(2)?.and_then(|o| u32::try_from(o).ok()),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Index;

    fn lib() -> LibraryId {
        LibraryId::from_u128(7)
    }

    /// Rows are written directly: these queries only ever see what
    /// `put_sidecar` and `apply_record` left behind, and their column
    /// contract is the schema.
    fn fixture() -> Index {
        let ix = Index::create_in_memory().unwrap();
        let c = ix.conn();
        c.execute(
            "INSERT INTO library (library_id, slug, name) VALUES (?1, 'family', 'Family')",
            [lib().as_str()],
        )
        .unwrap();
        let add = |id: &str, sort_ts: i64, captured: Option<&str>, trashed: bool, favorite: bool| {
            c.execute(
                "INSERT INTO asset (asset_id, library_id, sidecar_key, imported_at, sort_ts, captured_local, trashed_at, orientation, favorite)
                 VALUES (?1, ?2, ?1 || '.json', '2026-01-01T00:00:00Z', ?3, ?4, ?5, 6, ?6)",
                params![id, lib().as_str(), sort_ts, captured, trashed.then_some("2026-02-01T00:00:00Z"), favorite],
            )
            .unwrap();
            let hash = ContentHash::from_bytes(&fake_hash(id));
            c.execute(
                "INSERT INTO blob (library_id, content_hash, asset_id, role, locator, size, mime, original_name)
                 VALUES (?1, ?2, ?3, 'primary', 'p:' || ?3, 10, 'image/jpeg', ?3 || '.JPG')",
                params![lib().as_str(), hash.as_str(), id],
            )
            .unwrap();
            // A second blob must not make the asset appear twice.
            let hash = ContentHash::from_bytes(&fake_hash(&format!("{id}-video")));
            c.execute(
                "INSERT INTO blob (library_id, content_hash, asset_id, role, locator, size, mime)
                 VALUES (?1, ?2, ?3, 'live_video', 'p:v' || ?3, 10, 'video/quicktime')",
                params![lib().as_str(), hash.as_str(), id],
            )
            .unwrap();
        };
        // Seven dated assets, five of them within the same instant.
        add("D1", 9000, Some("2020-01-03T00:00:00"), false, false);
        for id in ["T5", "T2", "T4", "T1", "T3"] {
            add(id, 5000, Some("2020-01-02T00:00:00"), false, id == "T1");
        }
        add("D2", 1000, Some("2020-01-01T00:00:00"), false, true);
        add("GONE", 5000, Some("2020-01-02T00:00:00"), true, true);
        // Undated ones all carry the import time.
        for id in ["U2", "U1", "U3"] {
            add(id, 7000, None, false, id == "U3");
        }
        // Albums: A1 holds dated, undated and a trashed asset; A0 is empty;
        // A2 holds only a trashed one. Titles differ in case on purpose.
        for (id, title) in [("A1", "b"), ("A0", "A"), ("A2", "c")] {
            c.execute(
                "INSERT INTO album (album_id, library_id, title) VALUES (?1, ?2, ?3)",
                params![id, lib().as_str(), title],
            )
            .unwrap();
        }
        for (album, asset) in [
            ("A1", "D1"),
            ("A1", "T2"),
            ("A1", "U1"),
            ("A1", "U2"),
            ("A1", "GONE"),
            ("A2", "GONE"),
        ] {
            c.execute("INSERT INTO album_asset (album_id, asset_id) VALUES (?1, ?2)", [album, asset])
                .unwrap();
        }
        // Tags: `Beach` on some assets, one of them trashed; `beach2` apart.
        for (n, (name, fold)) in [("Beach", "beach"), ("beach2", "beach2")].into_iter().enumerate() {
            c.execute(
                "INSERT INTO tag (tag_id, library_id, name, fold) VALUES (?1, ?2, ?3, ?4)",
                params![n as i64 + 1, lib().as_str(), name, fold],
            )
            .unwrap();
        }
        for (tag, asset) in [(1, "D1"), (1, "T3"), (1, "U1"), (1, "GONE"), (2, "D2")] {
            c.execute(
                "INSERT INTO asset_tag (asset_id, tag_id, source) VALUES (?1, ?2, 0)",
                params![asset, tag],
            )
            .unwrap();
        }
        ix
    }

    fn fake_hash(seed: &str) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (i, b) in seed.bytes().cycle().take(32).enumerate() {
            out[i] = b.wrapping_add(i as u8);
        }
        out
    }

    fn walk(ix: &Index, undated: bool, page: u32) -> Vec<String> {
        let mut seen = Vec::new();
        let mut after: Option<TimelineCursor> = None;
        loop {
            let rows = timeline(ix.conn(), &lib(), undated, after.as_ref(), page).unwrap();
            let Some(last) = rows.last() else { break };
            after = Some(TimelineCursor {
                sort_ts: last.sort_ts,
                asset_id: last.asset_id.clone(),
            });
            seen.extend(rows.into_iter().map(|r| r.asset_id));
        }
        seen
    }

    fn collection_walk(ix: &Index, which: &Collection, page: u32) -> Vec<String> {
        let mut seen = Vec::new();
        let mut after: Option<CollectionCursor> = None;
        loop {
            let rows = collection(ix.conn(), &lib(), which, after.as_ref(), page).unwrap();
            let Some(last) = rows.last() else { break };
            after = Some(match &last.captured_local {
                Some(c) => CollectionCursor::Dated {
                    captured_local: c.clone(),
                    asset_id: last.asset_id.clone(),
                },
                None => CollectionCursor::Undated {
                    sort_ts: last.sort_ts,
                    asset_id: last.asset_id.clone(),
                },
            });
            seen.extend(rows.into_iter().map(|r| r.asset_id));
        }
        seen
    }

    #[test]
    fn a_collection_pages_join_up_at_every_page_size_and_puts_the_undated_last() {
        let ix = fixture();
        let cases = [
            (Collection::Album("A1".into()), vec!["D1", "T2", "U1", "U2"]),
            (Collection::Tag("Beach".into()), vec!["D1", "T3", "U1"]),
            (Collection::Favorite, vec!["T1", "D2", "U3"]),
            (Collection::Undated, vec!["U1", "U2", "U3"]),
        ];
        for (which, expected) in cases {
            assert_eq!(collection_ids(ix.conn(), &lib(), &which).unwrap(), expected, "{which:?}");
            for page in 1..=8 {
                assert_eq!(collection_walk(&ix, &which, page), expected, "{which:?} page size {page}");
            }
        }
    }

    fn searched(ix: &Index, filters: &Filters) -> Vec<String> {
        search_candidates(ix.conn(), &lib(), filters)
            .unwrap()
            .into_iter()
            .map(|c| c.asset_id)
            .collect()
    }

    #[test]
    fn search_candidates_are_the_photos_newest_first_without_the_trash_or_a_video() {
        let ix = fixture();
        let c = ix.conn();
        c.execute(
            "INSERT INTO asset (asset_id, library_id, sidecar_key, imported_at, sort_ts) VALUES ('V', ?1, 'V.json', 't', 8000)",
            [lib().as_str()],
        )
        .unwrap();
        c.execute(
            "INSERT INTO blob (library_id, content_hash, asset_id, role, locator, size, mime)
             VALUES (?1, ?2, 'V', 'primary', 'p:V', 10, 'video/mp4')",
            params![lib().as_str(), ContentHash::from_bytes(&fake_hash("V")).as_str()],
        )
        .unwrap();
        assert_eq!(
            searched(&ix, &Filters::default()),
            ["D1", "U1", "U2", "U3", "T1", "T2", "T3", "T4", "T5", "D2"]
        );
        let first = &search_candidates(c, &lib(), &Filters::default()).unwrap()[0];
        assert_eq!(first.content_hash, ContentHash::from_bytes(&fake_hash("D1")));
        assert_eq!(first.orientation, Some(6));
    }

    #[test]
    fn each_search_filter_narrows_the_candidates_and_filters_set_together_all_hold() {
        let ix = fixture();
        let only = |f: Filters| searched(&ix, &f);
        assert_eq!(
            only(Filters {
                album: Some("A1".into()),
                ..Default::default()
            }),
            ["D1", "U1", "U2", "T2"]
        );
        assert_eq!(
            only(Filters {
                tag: Some(" BEACH ".into()),
                ..Default::default()
            }),
            ["D1", "U1", "T3"]
        );
        assert_eq!(
            only(Filters {
                favorite: true,
                ..Default::default()
            }),
            ["U3", "T1", "D2"]
        );
        // Whole days, and a photo with no date is left out.
        assert_eq!(
            only(Filters {
                from: Some("2020-01-02".into()),
                ..Default::default()
            }),
            ["D1", "T1", "T2", "T3", "T4", "T5"]
        );
        assert_eq!(
            only(Filters {
                to: Some("2020-01-02".into()),
                ..Default::default()
            }),
            ["T1", "T2", "T3", "T4", "T5", "D2"]
        );
        assert_eq!(
            only(Filters {
                from: Some("2020-01-02".into()),
                to: Some("2020-01-02".into()),
                ..Default::default()
            }),
            ["T1", "T2", "T3", "T4", "T5"]
        );
        assert_eq!(
            only(Filters {
                album: Some("A1".into()),
                tag: Some("beach".into()),
                ..Default::default()
            }),
            ["D1", "U1"]
        );
        assert!(
            only(Filters {
                album: Some("A2".into()),
                ..Default::default()
            })
            .is_empty(),
            "only a trashed photo"
        );
        assert!(
            only(Filters {
                album: Some("1 OR 1=1".into()),
                ..Default::default()
            })
            .is_empty()
        );
    }

    #[test]
    fn a_person_filter_takes_the_photos_with_a_face_assigned_to_them_and_a_merged_id_counts() {
        let ix = fixture();
        let c = ix.conn();
        for person in ["MUM", "OLD"] {
            c.execute(
                "INSERT INTO person (person_id, library_id, name, changed_at, changed_by) VALUES (?1, ?2, ?1, 't', 'a')",
                params![person, lib().as_str()],
            )
            .unwrap();
        }
        for (asset, person, verdict) in [
            ("D1", "MUM", "assign"),
            ("T3", "MUM", "reject"),
            ("GONE", "MUM", "assign"),
            ("U2", "OLD", "assign"),
        ] {
            c.execute(
                "INSERT INTO face_decision (asset_id, x, y, w, h, person_id, verdict) VALUES (?1, 0, 0, 1000, 1000, ?2, ?3)",
                params![asset, person, verdict],
            )
            .unwrap();
        }
        let person = |id: &str| {
            searched(
                &ix,
                &Filters {
                    person: Some(id.into()),
                    ..Default::default()
                },
            )
        };
        assert_eq!(person("MUM"), ["D1"]);
        c.execute("UPDATE face_decision SET person_id = 'MUM' WHERE person_id = 'OLD'", [])
            .unwrap();
        c.execute("DELETE FROM person WHERE person_id = 'OLD'", []).unwrap();
        c.execute("INSERT INTO person_alias (from_id, to_id) VALUES ('OLD', 'MUM')", [])
            .unwrap();
        assert_eq!(person("OLD"), ["D1", "U2"]);
        assert_eq!(
            searched(
                &ix,
                &Filters {
                    person: Some("MUM".into()),
                    favorite: true,
                    ..Default::default()
                }
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_person_lists_the_assets_with_a_face_assigned_to_them_and_a_merged_id_lists_the_survivors() {
        let ix = fixture();
        let c = ix.conn();
        for person in ["MUM", "OLD"] {
            c.execute(
                "INSERT INTO person (person_id, library_id, name, changed_at, changed_by) VALUES (?1, ?2, ?1, 't', 'a')",
                params![person, lib().as_str()],
            )
            .unwrap();
        }
        let face = |asset: &str, x: i64, w: i64, person: &str, verdict: &str| {
            c.execute(
                "INSERT INTO face_decision (asset_id, x, y, w, h, person_id, verdict) VALUES (?1, ?2, 0, ?3, ?3, ?4, ?5)",
                params![asset, x, w, person, verdict],
            )
            .unwrap();
        };
        face("D1", 0, 1000, "MUM", "assign");
        face("U2", 0, 3000, "MUM", "assign");
        face("T3", 0, 1000, "MUM", "reject");
        // In the trash: not listed, and not the cover though it is the largest.
        face("GONE", 0, 5000, "MUM", "assign");
        face("T4", 0, 2000, "OLD", "assign");
        let mum = Collection::Person("MUM".into());
        assert_eq!(collection_ids(c, &lib(), &mum).unwrap(), ["D1", "U2"]);
        let covers = person_covers(c, &lib()).unwrap();
        let shown: Vec<(&str, &str)> = covers.iter().map(|(p, f)| (p.as_str(), f.asset.as_str())).collect();
        assert_eq!(shown, [("MUM", "U2"), ("OLD", "T4")]);

        // OLD is merged into MUM: its id now stands for MUM.
        c.execute("DELETE FROM face_decision WHERE person_id = 'OLD'", []).unwrap();
        c.execute("DELETE FROM person WHERE person_id = 'OLD'", []).unwrap();
        c.execute("INSERT INTO person_alias (from_id, to_id) VALUES ('OLD', 'MUM')", [])
            .unwrap();
        let old = Collection::Person("OLD".into());
        assert!(has_person(c, &lib(), "OLD").unwrap());
        assert_eq!(collection_ids(c, &lib(), &old).unwrap(), ["D1", "U2"]);
        assert!(!has_person(c, &lib(), "NOBODY").unwrap());
        assert!(
            collection_ids(c, &lib(), &Collection::Person("NOBODY".into()))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_tag_is_matched_whatever_its_case_and_spaces() {
        let ix = fixture();
        let ids = collection_ids(ix.conn(), &lib(), &Collection::Tag(" BEACH ".into())).unwrap();
        assert_eq!(ids, ["D1", "T3", "U1"]);
    }

    #[test]
    fn albums_are_listed_by_title_with_counts_and_a_cover() {
        let ix = fixture();
        let found = albums(ix.conn(), &lib()).unwrap();
        let titles: Vec<&str> = found.iter().map(|a| a.title.as_str()).collect();
        assert_eq!(titles, ["A", "b", "c"]);
        let (a0, a1, a2) = (&found[0], &found[1], &found[2]);
        assert_eq!((a0.album_id.as_str(), a0.count, a0.cover.is_none()), ("A0", 0, true));
        assert_eq!((a2.album_id.as_str(), a2.count, a2.cover.is_none()), ("A2", 0, true));
        assert_eq!((a1.album_id.as_str(), a1.count), ("A1", 4));
        assert_eq!(a1.cover.as_ref().unwrap().asset_id, "D1");
        assert!(has_album(ix.conn(), &lib(), "A0").unwrap());
        assert!(!has_album(ix.conn(), &lib(), "nope").unwrap());
        assert!(!has_album(ix.conn(), &LibraryId::from_u128(8), "A0").unwrap());
    }

    #[test]
    fn tags_count_only_assets_not_in_the_trash_and_omit_empty_ones() {
        let ix = fixture();
        ix.conn()
            .execute(
                "INSERT INTO tag (tag_id, library_id, name, fold) VALUES (3, ?1, 'Empty', 'empty')",
                [lib().as_str()],
            )
            .unwrap();
        ix.conn()
            .execute(
                "INSERT INTO tag (tag_id, library_id, name, fold) VALUES (4, ?1, 'Gone', 'gone')",
                [lib().as_str()],
            )
            .unwrap();
        ix.conn()
            .execute("INSERT INTO asset_tag (asset_id, tag_id, source) VALUES ('GONE', 4, 0)", [])
            .unwrap();
        let found = tags(ix.conn(), &lib()).unwrap();
        let pairs: Vec<(&str, u64)> = found.iter().map(|t| (t.name.as_str(), t.count)).collect();
        assert_eq!(pairs, [("Beach", 3), ("beach2", 1)]);
    }

    #[test]
    fn rows_say_whether_the_asset_is_a_favourite() {
        let ix = fixture();
        let flags = |rows: Vec<TimelineRow>| rows.into_iter().map(|r| (r.asset_id, r.favorite)).collect::<Vec<_>>();
        let dated = flags(timeline(ix.conn(), &lib(), false, None, 100).unwrap());
        assert_eq!(
            dated.iter().filter(|(_, f)| *f).map(|(i, _)| i.as_str()).collect::<Vec<_>>(),
            ["T1", "D2"]
        );
        let all = flags(collection(ix.conn(), &lib(), &Collection::Album("A1".into()), None, 100).unwrap());
        assert!(all.iter().all(|(_, f)| !f));
        let favs = flags(collection(ix.conn(), &lib(), &Collection::Favorite, None, 100).unwrap());
        assert!(favs.iter().all(|(_, f)| *f) && favs.len() == 3);
    }

    #[test]
    fn pages_join_up_whatever_their_size_even_inside_a_run_of_equal_times() {
        let ix = fixture();
        let dated = ["D1", "T1", "T2", "T3", "T4", "T5", "D2"];
        for page in 1..=8 {
            assert_eq!(walk(&ix, false, page), dated, "page size {page}");
            assert_eq!(walk(&ix, true, page), ["U1", "U2", "U3"], "page size {page}");
        }
    }

    #[test]
    fn counts_match_what_the_timeline_shows() {
        let ix = fixture();
        assert_eq!(timeline_counts(ix.conn(), &lib()).unwrap(), (7, 3));
        assert_eq!(timeline_counts(ix.conn(), &LibraryId::from_u128(8)).unwrap(), (0, 0));
    }

    #[test]
    fn rows_carry_the_primary_blob() {
        let ix = fixture();
        let first = &timeline(ix.conn(), &lib(), false, None, 1).unwrap()[0];
        assert_eq!(first.mime, "image/jpeg");
        assert_eq!(first.orientation, Some(6));
        assert_eq!(first.original_name.as_deref(), Some("D1.JPG"));
        assert_eq!(first.captured_local.as_deref(), Some("2020-01-03T00:00:00"));

        let blob = primary_blob(ix.conn(), "D1").unwrap().unwrap();
        assert_eq!(blob.locator.as_str(), "p:D1");
        assert_eq!(blob.orientation, Some(6));
        assert_eq!(blob.dimensions, None, "only when the file said so");
        ix.conn()
            .execute("UPDATE asset SET width = 4032, height = 3024 WHERE asset_id = 'D1'", [])
            .unwrap();
        assert_eq!(primary_blob(ix.conn(), "D1").unwrap().unwrap().dimensions, Some((4032, 3024)));
        assert_eq!(blob.library_id, lib());
        assert_eq!(blob.content_hash.as_str(), first.content_hash);
        assert_eq!(primary_blob(ix.conn(), "GONE").unwrap(), None, "trashed");
        assert_eq!(primary_blob(ix.conn(), "nope").unwrap(), None);
    }

    fn alias(ix: &Index, from: &str, to: &str) {
        ix.conn()
            .execute(
                "INSERT INTO asset_alias (alias_id, library_id, asset_id, sidecar_key) VALUES (?1, ?2, ?3, ?1 || '.json')",
                params![from, lib().as_str(), to],
            )
            .unwrap();
    }

    #[test]
    fn an_asset_names_its_library() {
        let ix = fixture();
        assert_eq!(asset_library(ix.conn(), "D1").unwrap(), Some(lib()));
    }

    #[test]
    fn a_merged_id_names_the_library_of_the_asset_it_was_merged_into() {
        let ix = fixture();
        alias(&ix, "OLD", "D1");
        assert_eq!(asset_library(ix.conn(), "OLD").unwrap(), Some(lib()));
    }

    #[test]
    fn an_unknown_or_malformed_id_has_no_library() {
        let ix = fixture();
        let long = "x".repeat(300);
        for id in ["", "nope", long.as_str(), "'; DROP TABLE asset; --"] {
            assert_eq!(asset_library(ix.conn(), id).unwrap(), None, "{id:?}");
        }
    }

    #[test]
    fn an_asset_in_the_trash_still_has_a_library() {
        let ix = fixture();
        assert_eq!(asset_library(ix.conn(), "GONE").unwrap(), Some(lib()));
    }

    #[test]
    fn a_row_says_whether_the_asset_has_a_video_half() {
        let ix = bare_index();
        insert_asset(&ix, "LIVE", &lib(), false);
        insert_blob(&ix, "LIVE", "primary", "LIVE.HEIC", 10);
        insert_blob(&ix, "LIVE", "live_video", "LIVE.MOV", 10);
        insert_asset(&ix, "PLAIN", &lib(), false);
        insert_blob(&ix, "PLAIN", "primary", "PLAIN.JPG", 10);
        let rows = timeline(ix.conn(), &lib(), true, None, 10).unwrap();
        let flags: Vec<(&str, bool)> = rows.iter().map(|r| (r.asset_id.as_str(), r.live_video)).collect();
        assert_eq!(flags, [("LIVE", true), ("PLAIN", false)]);
    }

    #[test]
    fn a_blob_is_found_by_its_role() {
        let ix = fixture();
        let primary = PrimaryBlob::with_role(ix.conn(), "D1", "primary").unwrap().unwrap();
        let video = PrimaryBlob::with_role(ix.conn(), "D1", "live_video").unwrap().unwrap();
        assert_eq!(primary.locator.as_str(), "p:D1");
        assert_eq!(primary.mime, "image/jpeg");
        assert_eq!(primary.content_hash, ContentHash::from_bytes(&fake_hash("D1")));
        assert_eq!(video.locator.as_str(), "p:vD1");
        assert_eq!(video.mime, "video/quicktime");
        assert_eq!(video.content_hash, ContentHash::from_bytes(&fake_hash("D1-video")));
        assert_eq!(PrimaryBlob::with_role(ix.conn(), "D1", "raw").unwrap(), None);
    }

    #[test]
    fn the_id_of_a_merged_asset_finds_the_asset_it_was_merged_into() {
        let ix = fixture();
        alias(&ix, "OLD", "D1");
        let kept = primary_blob(ix.conn(), "D1").unwrap();
        assert!(kept.is_some());
        assert_eq!(primary_blob(ix.conn(), "OLD").unwrap(), kept);
        alias(&ix, "OLDER", "OLD");
        assert_eq!(primary_blob(ix.conn(), "OLDER").unwrap(), kept, "a chain");
        assert_eq!(
            PrimaryBlob::with_role(ix.conn(), "OLDER", "live_video").unwrap(),
            PrimaryBlob::with_role(ix.conn(), "D1", "live_video").unwrap()
        );
        alias(&ix, "C1", "C2");
        alias(&ix, "C2", "C1");
        assert_eq!(primary_blob(ix.conn(), "C1").unwrap(), None, "a cycle ends");
    }

    #[test]
    fn a_trashed_asset_has_no_blob_under_any_role() {
        let ix = fixture();
        for role in ["primary", "live_video", "raw"] {
            assert_eq!(PrimaryBlob::with_role(ix.conn(), "GONE", role).unwrap(), None, "{role}");
        }
    }

    /// A dated asset with one primary blob, written as `put_sidecar` and `apply_record` would leave it.
    fn put_dated(ix: &Index, id: &str, sort_ts: i64, captured: &str, trashed: bool) {
        let c = ix.conn();
        c.execute(
            "INSERT INTO asset (asset_id, library_id, sidecar_key, imported_at, sort_ts, captured_local, trashed_at,
                                width, height, rotation)
             VALUES (?1, ?2, ?1 || '.json', '2026-01-01T00:00:00Z', ?3, ?4, ?5, 96, 64, 270)",
            params![
                id,
                lib().as_str(),
                sort_ts,
                captured,
                trashed.then_some("2026-02-01T00:00:00Z")
            ],
        )
        .unwrap();
        let hash = ContentHash::from_bytes(&fake_hash(id));
        c.execute(
            "INSERT INTO blob (library_id, content_hash, asset_id, role, locator, size, mime)
             VALUES (?1, ?2, ?3, 'primary', 'p:' || ?3, 10, 'video/quicktime')",
            params![lib().as_str(), hash.as_str(), id],
        )
        .unwrap();
    }

    /// The fixture's dated and undated assets, a month's end photographed in two zones, a run of
    /// equal times, and one in the trash.
    fn months_fixture() -> Index {
        let ix = fixture();
        // 23:30 on 31 October at -04:00 is 03:30 UTC on 1 November ...
        put_dated(&ix, "LATE", 1_604_201_400_000, "2020-10-31T23:30:00", false);
        // ... and 00:10 on 1 November at +09:00 is 15:10 UTC on 31 October, earlier.
        put_dated(&ix, "EARLY", 1_604_157_000_000, "2020-11-01T00:10:00", false);
        for id in ["N3", "N1", "N2"] {
            put_dated(&ix, id, 1_605_000_000_000, "2020-11-10T12:00:00", false);
        }
        put_dated(&ix, "N0", 1_606_000_000_000, "2020-11-21T09:00:00", false);
        put_dated(&ix, "DEC", 1_607_000_000_000, "2020-12-31T23:59:59", false);
        put_dated(&ix, "BIN", 1_605_500_000_000, "2020-11-15T00:00:00", true);
        ix
    }

    fn walk_month(ix: &Index, m: &str, page: u32) -> Vec<String> {
        let mut seen = Vec::new();
        let mut after: Option<MonthCursor> = None;
        loop {
            let rows = month(ix.conn(), &lib(), m, after.as_ref(), page).unwrap();
            let Some(last) = rows.last() else { break };
            after = Some(MonthCursor {
                captured_local: last.captured_local.clone().unwrap(),
                asset_id: last.asset_id.clone(),
            });
            seen.extend(rows.into_iter().map(|r| r.asset_id));
        }
        seen
    }

    #[test]
    fn each_photo_is_in_the_month_of_its_own_wall_clock_and_the_counts_add_up() {
        let ix = months_fixture();
        let all = months(ix.conn(), &lib()).unwrap();
        let pairs: Vec<(&str, u64)> = all.iter().map(|m| (m.month.as_str(), m.count)).collect();
        assert_eq!(pairs, [("2020-12", 1), ("2020-11", 5), ("2020-10", 1), ("2020-01", 7)]);
        let total: u64 = all.iter().map(|m| m.count).sum();
        assert_eq!(total, timeline_counts(ix.conn(), &lib()).unwrap().0);
        assert_eq!(walk_month(&ix, "2020-10", 10), ["LATE"]);
        assert!(walk_month(&ix, "2020-11", 10).contains(&"EARLY".to_owned()));
        assert_eq!(months(ix.conn(), &LibraryId::from_u128(8)).unwrap(), []);
    }

    #[test]
    fn paging_a_month_gives_every_row_once_in_order_even_through_equal_times() {
        let ix = months_fixture();
        for page in 1..=7 {
            assert_eq!(
                walk_month(&ix, "2020-11", page),
                ["N0", "N1", "N2", "N3", "EARLY"],
                "page size {page}"
            );
            assert_eq!(walk_month(&ix, "2020-12", page), ["DEC"], "page size {page}");
            assert_eq!(
                walk_month(&ix, "2020-01", page),
                ["D1", "T1", "T2", "T3", "T4", "T5", "D2"],
                "page size {page}"
            );
        }
        assert_eq!(walk_month(&ix, "2019-12", 3), Vec::<String>::new());
        assert_eq!(month_after("2020-12"), "2021-01");
        assert_eq!(month_after("2020-09"), "2020-10");
    }

    #[test]
    fn a_row_carries_the_stored_size_and_the_quarter_turn() {
        let ix = months_fixture();
        let row = &month(ix.conn(), &lib(), "2020-12", None, 1).unwrap()[0];
        assert_eq!((row.width, row.height, row.rotation), (Some(96), Some(64), Some(270)));
        assert_eq!(row.captured_local.as_deref(), Some("2020-12-31T23:59:59"));
        let row = &timeline(ix.conn(), &lib(), false, None, 1).unwrap()[0];
        assert_eq!((row.width, row.height, row.rotation), (Some(96), Some(64), Some(270)));
        let first_of_fixture = &walk(&ix, true, 1)[0];
        let undated = &timeline(ix.conn(), &lib(), true, None, 1).unwrap()[0];
        assert_eq!(&undated.asset_id, first_of_fixture);
        assert_eq!((undated.width, undated.height, undated.rotation), (None, None, None));
    }

    fn plan_of(ix: &Index, sql: &str, params: impl rusqlite::Params) -> String {
        let plan: Vec<String> = ix
            .conn()
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map(params, |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        plan.join(" / ")
    }

    #[test]
    fn the_months_and_a_month_read_the_local_index_in_order_instead_of_sorting() {
        let ix = months_fixture();
        let plan = plan_of(&ix, MONTHS_SQL, params![lib().as_str(), role::PRIMARY]);
        assert!(plan.contains("asset_local"), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
        let plan = plan_of(
            &ix,
            &with_row_columns(MONTH_SQL, 6, 7),
            params![lib().as_str(), "2020-11", "2020-12", "", 10, role::PRIMARY, role::LIVE_VIDEO],
        );
        assert!(plan.contains("asset_local"), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }

    #[test]
    fn the_timeline_still_reads_its_own_index_with_the_local_one_beside_it() {
        let ix = months_fixture();
        let plan = plan_of(
            &ix,
            &with_row_columns(TIMELINE_SQL, 6, 7),
            params![lib().as_str(), false, i64::MAX, "", 10, role::PRIMARY, role::LIVE_VIDEO],
        );
        assert!(plan.contains("asset_timeline"), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }

    /// Trash `id` at `at` (it must exist).
    fn trash_at(ix: &Index, id: &str, at: &str) {
        ix.conn()
            .execute("UPDATE asset SET trashed_at = ?2 WHERE asset_id = ?1", params![id, at])
            .unwrap();
    }

    /// Five trashed assets over three instants, one with two blobs, one
    /// restored, one of another library.
    fn trash_fixture() -> Index {
        let ix = bare_index();
        for id in ["A1", "A2", "A3", "A4", "A5", "LIVE", "BACK"] {
            insert_asset(&ix, id, &lib(), false);
            insert_blob(&ix, id, "primary", &format!("{id}.JPG"), 10);
        }
        insert_blob(&ix, "LIVE", "live_video", "LIVE.MOV", 5);
        insert_asset(&ix, "OTHER", &LibraryId::from_u128(8), false);
        insert_blob(&ix, "OTHER", "primary", "OTHER.JPG", 10);
        trash_at(&ix, "OTHER", "2026-02-01T00:00:00Z");
        for (id, at) in [
            ("A1", "2026-02-01T00:00:00Z"),
            ("A3", "2026-02-02T00:00:00Z"),
            ("A2", "2026-02-02T00:00:00Z"),
            ("LIVE", "2026-02-02T00:00:00Z"),
            ("A4", "2026-02-03T00:00:00Z"),
        ] {
            trash_at(&ix, id, at);
        }
        ix
    }

    #[test]
    fn paging_through_the_trash_two_at_a_time_gives_every_asset_once() {
        let ix = trash_fixture();
        let mut seen = Vec::new();
        let mut after: Option<TrashCursor> = None;
        loop {
            let rows = trash(ix.conn(), &lib(), after.as_ref(), 2, true).unwrap();
            let Some(last) = rows.last() else { break };
            after = Some(TrashCursor {
                trashed_at: last.trashed_at.clone(),
                asset_id: last.row.asset_id.clone(),
            });
            seen.extend(rows.into_iter().map(|r| r.row.asset_id));
        }
        assert_eq!(seen, ["A4", "A2", "A3", "LIVE", "A1"]);
        assert_eq!(trash_count(ix.conn(), &lib(), true).unwrap(), 5);
        assert_eq!(trash_count(ix.conn(), &LibraryId::from_u128(9), true).unwrap(), 0);
    }

    #[test]
    fn a_trash_row_has_the_timeline_columns_and_the_time_it_was_trashed() {
        let ix = trash_fixture();
        let rows = trash(ix.conn(), &lib(), None, 10, true).unwrap();
        let live = rows.iter().find(|r| r.row.asset_id == "LIVE").unwrap();
        assert!(live.row.live_video);
        assert_eq!(live.row.mime, "image/jpeg");
        assert_eq!(live.row.original_name.as_deref(), Some("LIVE.JPG"));
        assert_eq!(live.trashed_at, "2026-02-02T00:00:00Z");
        assert!(rows.iter().all(|r| r.row.asset_id != "BACK" && r.row.asset_id != "OTHER"));
    }

    #[test]
    fn the_trash_reads_the_timeline_index() {
        let ix = trash_fixture();
        let plan: Vec<String> = ix
            .conn()
            .prepare(
                "EXPLAIN QUERY PLAN
                 SELECT a.asset_id FROM asset a JOIN blob b ON b.asset_id = a.asset_id AND b.role = 'primary'
                 WHERE a.library_id = 'x' AND a.trashed_at IS NOT NULL
                   AND a.trashed_at <= 'y' AND (a.trashed_at < 'y' OR a.asset_id > 'z')
                 ORDER BY a.trashed_at DESC, a.asset_id LIMIT 10",
            )
            .unwrap()
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let plan = plan.join(" / ");
        assert!(plan.contains("asset_timeline"), "{plan}");
    }

    #[test]
    fn expired_includes_the_instant_itself_and_adds_up_every_blob() {
        let ix = trash_fixture();
        let got = expired(ix.conn(), &lib(), "2026-02-02T00:00:00Z").unwrap();
        let got: Vec<(&str, u64)> = got.iter().map(|e| (e.asset_id.as_str(), e.bytes)).collect();
        assert_eq!(got, [("A1", 10), ("A2", 10), ("A3", 10), ("LIVE", 15)]);
        let none = expired(ix.conn(), &lib(), "2026-02-01T23:59:59Z").unwrap();
        assert_eq!(none.len(), 1, "one second earlier leaves out the second day");
        assert_eq!(none[0].asset_id, "A1");
    }

    #[test]
    fn an_expired_asset_without_a_primary_blob_still_counts() {
        let ix = bare_index();
        insert_asset(&ix, "NOPRIMARY", &lib(), true);
        insert_blob(&ix, "NOPRIMARY", "live_video", "V.MOV", 7);
        insert_asset(&ix, "EMPTY", &lib(), true);
        let got = expired(ix.conn(), &lib(), "2026-02-01T00:00:00Z").unwrap();
        let got: Vec<(&str, u64)> = got.iter().map(|e| (e.asset_id.as_str(), e.bytes)).collect();
        assert_eq!(got, [("EMPTY", 0), ("NOPRIMARY", 7)]);
    }

    #[test]
    fn content_is_trashed_with_the_asset_that_holds_it_under_any_role() {
        let ix = trash_fixture();
        let primary = ContentHash::from_bytes(&fake_hash("A1-primary"));
        let video = ContentHash::from_bytes(&fake_hash("LIVE-live_video"));
        let kept = ContentHash::from_bytes(&fake_hash("BACK-primary"));
        let other = ContentHash::from_bytes(&fake_hash("OTHER-primary"));
        assert_eq!(trashed_with(ix.conn(), &lib(), &primary).unwrap().as_deref(), Some("A1"));
        assert_eq!(trashed_with(ix.conn(), &lib(), &video).unwrap().as_deref(), Some("LIVE"));
        assert_eq!(trashed_with(ix.conn(), &lib(), &kept).unwrap(), None, "not in the trash");
        assert_eq!(trashed_with(ix.conn(), &lib(), &other).unwrap(), None, "another library's");
    }

    #[test]
    fn those_among_some_ids_in_the_trash_come_back_in_order_without_repeats() {
        let ix = trash_fixture();
        let ids: Vec<String> = ["A4", "BACK", "A1", "OTHER", "A4", "nope", "A2"].map(String::from).to_vec();
        assert_eq!(trashed_among(ix.conn(), &lib(), &ids).unwrap(), ["A4", "A1", "A2"]);
        assert!(trashed_among(ix.conn(), &lib(), &[]).unwrap().is_empty());
    }

    #[test]
    fn a_locator_names_the_content_of_the_row_that_holds_it() {
        let ix = trash_fixture();
        let hash = ContentHash::from_bytes(&fake_hash("A1-primary"));
        let at = Locator::from_raw(format!("p:{}", hash.as_str()));
        assert_eq!(blob_at(ix.conn(), &lib(), &at).unwrap(), Some(hash));
        assert_eq!(blob_at(ix.conn(), &LibraryId::from_u128(8), &at).unwrap(), None);
        assert_eq!(
            blob_at(ix.conn(), &lib(), &Locator::from_raw("p:nothing".to_owned())).unwrap(),
            None
        );
    }

    fn bare_index() -> Index {
        let ix = Index::create_in_memory().unwrap();
        for (id, slug) in [(lib(), "family"), (LibraryId::from_u128(8), "other")] {
            ix.conn()
                .execute(
                    "INSERT INTO library (library_id, slug, name) VALUES (?1, ?2, ?2)",
                    params![id.as_str(), slug],
                )
                .unwrap();
        }
        ix
    }

    fn insert_asset(ix: &Index, id: &str, library: &LibraryId, trashed: bool) {
        ix.conn()
            .execute(
                "INSERT INTO asset (asset_id, library_id, sidecar_key, imported_at, sort_ts, trashed_at)
                 VALUES (?1, ?2, ?1 || '.json', '2026-01-01T00:00:00Z', 0, ?3)",
                params![id, library.as_str(), trashed.then_some("2026-02-01T00:00:00Z")],
            )
            .unwrap();
    }

    fn insert_blob(ix: &Index, id: &str, role: &str, name: &str, size: i64) -> ContentHash {
        let hash = ContentHash::from_bytes(&fake_hash(&format!("{id}-{role}")));
        ix.conn()
            .execute(
                "INSERT INTO blob (library_id, content_hash, asset_id, role, locator, size, mime, original_name)
                 VALUES ((SELECT library_id FROM asset WHERE asset_id = ?3), ?2, ?3, ?4, 'p:' || ?2, ?5, 'image/jpeg', ?6)",
                params![hash.as_str(), hash.as_str(), id, role, size, name],
            )
            .unwrap();
        hash
    }

    fn tag(ix: &Index, library: &LibraryId, tag_id: i64, name: &str) {
        ix.conn()
            .execute(
                "INSERT INTO tag (tag_id, library_id, name, fold) VALUES (?1, ?2, ?3, lower(?3))",
                params![tag_id, library.as_str(), name],
            )
            .unwrap();
    }

    fn carry(ix: &Index, id: &str, tag_id: i64) {
        ix.conn()
            .execute(
                "INSERT INTO asset_tag (asset_id, tag_id, source) VALUES (?1, ?2, 2)",
                params![id, tag_id],
            )
            .unwrap();
    }

    #[test]
    fn blobs_are_found_by_imported_name_and_size_only() {
        let ix = bare_index();
        for id in ["A1", "A2", "A3", "A4", "A5"] {
            insert_asset(&ix, id, &lib(), id == "A4");
        }
        let hit = insert_blob(&ix, "A1", "primary", "IMG_1.JPG", 100);
        insert_blob(&ix, "A2", "primary", "IMG_1.JPG", 101);
        insert_blob(&ix, "A3", "primary", "IMG_2.JPG", 100);
        insert_blob(&ix, "A4", "primary", "IMG_1.JPG", 100);
        insert_blob(&ix, "A5", "live_video", "IMG_1.JPG", 100);
        let found = primary_blobs_named(ix.conn(), &lib(), "IMG_1.JPG", 100).unwrap();
        assert_eq!(
            found,
            [NamedBlob {
                asset_id: "A1".into(),
                content_hash: hit
            }]
        );
        let other = LibraryId::from_u128(8);
        assert!(primary_blobs_named(ix.conn(), &other, "IMG_1.JPG", 100).unwrap().is_empty());
        insert_asset(&ix, "O1", &other, false);
        let theirs = insert_blob(&ix, "O1", "primary", "IMG_1.JPG", 100);
        assert_eq!(
            primary_blobs_named(ix.conn(), &other, "IMG_1.JPG", 100).unwrap(),
            [NamedBlob {
                asset_id: "O1".into(),
                content_hash: theirs
            }]
        );
        assert_eq!(primary_blobs_named(ix.conn(), &lib(), "IMG_1.JPG", 100).unwrap().len(), 1);
    }

    #[test]
    fn an_asset_s_values_say_what_it_has() {
        let ix = bare_index();
        insert_asset(&ix, "FULL", &lib(), false);
        insert_asset(&ix, "EMPTY", &lib(), false);
        let c = ix.conn();
        c.execute(
            "UPDATE asset SET captured_local = '2015-07-04T20:00:00', captured_offset = 60,
                              description = 'Sand', lat = 1.5, lon = 2.5, favorite = 1, rating = 4
             WHERE asset_id = 'FULL'",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO asset_field (asset_id, name, source, value)
             VALUES ('FULL', 'captured', 1, '{\"local\":\"2015-07-04T19:00:00\",\"offset_min\":0}')",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO asset_field (asset_id, name, source, value)
             VALUES ('FULL', 'captured', 2, '{\"local\":\"2015-07-04T20:00:00\",\"offset_min\":60}')",
            [],
        )
        .unwrap();
        tag(&ix, &lib(), 1, "Beach");
        tag(&ix, &lib(), 2, "time zone unknown");
        carry(&ix, "FULL", 2);
        carry(&ix, "FULL", 1);
        assert_eq!(
            asset_values(c, "FULL").unwrap().unwrap(),
            AssetValues {
                captured_local: Some("2015-07-04T20:00:00".into()),
                captured_offset: Some(60),
                exif_captured_local: Some("2015-07-04T19:00:00".into()),
                description: Some("Sand".into()),
                has_place: true,
                favorite: true,
                rating: Some(4),
                tags: vec!["beach".into(), "time zone unknown".into()],
            }
        );
        let nothing = AssetValues {
            captured_local: None,
            captured_offset: None,
            exif_captured_local: None,
            description: None,
            has_place: false,
            favorite: false,
            rating: None,
            tags: vec![],
        };
        assert_eq!(asset_values(c, "EMPTY").unwrap().unwrap(), nothing);
        c.execute("UPDATE asset SET description = '' WHERE asset_id = 'EMPTY'", [])
            .unwrap();
        assert_eq!(
            asset_values(c, "EMPTY").unwrap().unwrap(),
            nothing,
            "empty description is none"
        );
        assert_eq!(asset_values(c, "nope").unwrap(), None);
    }

    #[test]
    fn tagged_assets_are_listed_with_their_capture_times() {
        let ix = bare_index();
        let other = LibraryId::from_u128(8);
        for id in ["B1", "B2", "B3"] {
            insert_asset(&ix, id, &lib(), id == "B2");
        }
        insert_asset(&ix, "O1", &other, false);
        ix.conn()
            .execute(
                "UPDATE asset SET captured_local = '2020-01-02T03:04:05', captured_offset = -300 WHERE asset_id = 'B1'",
                [],
            )
            .unwrap();
        tag(&ix, &lib(), 1, "time zone unknown");
        tag(&ix, &lib(), 2, "Beach");
        tag(&ix, &other, 3, "time zone unknown");
        carry(&ix, "B1", 1);
        carry(&ix, "B2", 1);
        carry(&ix, "B3", 2);
        carry(&ix, "O1", 3);
        assert_eq!(
            assets_tagged(ix.conn(), &lib(), "time zone unknown").unwrap(),
            [TaggedAsset {
                asset_id: "B1".into(),
                captured_local: Some("2020-01-02T03:04:05".into()),
                captured_offset: Some(-300),
            }]
        );
        assert!(assets_tagged(ix.conn(), &lib(), "nothing").unwrap().is_empty());
    }
}

//! The SQLite index (design doc §7).
//!
//! It is a cache: everything here is a deterministic function of the sidecars
//! and the journal under `meta/`. There are deliberately no migrations: a
//! schema change bumps [`SCHEMA_VERSION`] and the index is rebuilt.
//!
//! There is exactly **one** way a sidecar becomes rows ([`put_sidecar`]) and
//! one way a journal record changes rows ([`apply_record`]). Live updates,
//! startup replay and full rebuild all go through them, which is what makes
//! "rebuilt index == live index" hold.

mod apply;
mod brought;
mod detail;
mod dump;
mod face_match;
mod feed;
mod file;
mod place;
mod query;
mod similar;

pub use apply::{Applied, apply_record, missing_assets, parse_field_value, prune_ops, validate_op};
pub use brought::{Brought, brings, brought_album, brought_on};
pub use detail::{DetailFile, DetailRow, asset_detail};
pub use dump::dump;
pub use face_match::{
    FaceMatch, PersonFace, UnsureCursor, clear_face_matches, face_matches, has_face_matches, matched_on, person_faces_on,
    person_unsure_first, put_face_matches,
};
pub use feed::{Change, ChangeKind, album, can_continue, changes_after, feed_head, newest_open, open_feed};
pub use file::{IndexFile, for_sqlite};
pub use place::{
    Looked, Marked, Placed, Position, clear_looked, has_looked, positions_to_look, positions_to_look_count, put_landmarks,
    put_places,
};
pub use query::{
    AlbumRow, ArrivedPhoto, AssetValues, CollectRow, Collection, CollectionCursor, Expired, FaceCandidate, FaceDecision,
    FaceDecisions, FaceSettings, Filters, GuestAsset, MonthCount, MonthCursor, NamedBlob, NamedFile, PersonRow, PrimaryBlob,
    SearchCandidate, TagCount, TaggedAsset, TimelineCursor, TimelineRow, TrashCursor, TrashRow, Verdict, album_by_id,
    album_collect_link, album_library, album_shown, album_shown_to, albums, albums_shown_holding, albums_shown_holding_to,
    asset_has_tag, asset_library, asset_shown, asset_shown_to, asset_values, asset_waiting, assets_tagged, blob_at, blobs_named,
    collect_file_count, collect_link, collect_usage, collection, collection_ids, expired, face_candidates, face_decisions,
    face_decisions_on, face_settings, guest_assets, has_album, has_person, in_album, members_of_library, month, months,
    person_covers, persons, persons_of_member, photo_bytes, photos_by_arrival, primary_blob, primary_blobs_named, purged_hashes,
    purges, rows_of, search_candidates, shown_albums, shown_albums_to, tags, timeline, timeline_counts, trash, trash_count,
    trashed_among, trashed_with, waiting_in_album,
};
pub use similar::{Distinct, SimilarPhoto, Taken, distinct_about, distinct_sets, kept_groups, similar_photos};

use fotela_protocol::{ContentHash, Exif, Exposure, Gps, LibraryDoc, LibraryId, Locator, SidecarFile, SidecarKey, Timestamp};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::path::Path;

/// Bump on any schema change, and on any change to what a journal record does to the index:
/// a build that skips a record must not keep an index made by one that applied it. A mismatch
/// means "rebuild", never "migrate".
pub const SCHEMA_VERSION: i32 = 23;

/// `asset_field.source` / `asset_tag.source`.
pub mod source {
    pub const ML: i64 = 0;
    pub const EXIF: i64 = 1;
    pub const USER: i64 = 2;
}

#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("index database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, IndexError>;

pub struct Index {
    conn: Connection,
    file: IndexFile,
}

/// What sidecars and journal make, parents before children.
const REBUILT: &[&str] = &[
    "library",
    "asset",
    "blob",
    "asset_field",
    "asset_alias",
    "tag",
    "asset_tag",
    "album",
    "album_asset",
    "album_grant",
    "album_collect",
    "album_left",
    "person",
    "person_alias",
    "face_decision",
    "face_ignored",
    "face_skipped",
    "distinct_set",
    "distinct_asset",
    "brought_asset",
    "brought_album",
    "purged",
    "applied_op",
];

const FED: &[&str] = &["feed_open", "feed_change", "feed_head"];

#[cfg(test)]
mod cipher_tests;

#[cfg(test)]
mod replace_tests {
    use super::*;

    #[test]
    fn every_table_is_replaced_or_known_to_stay() {
        let dir = tempfile::tempdir().unwrap();
        let index = Index::create(&IndexFile::plain(dir.path().join("index.db")), true).unwrap();
        let mut stmt = index
            .conn()
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
            .unwrap();
        let there: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let stay = [
            "asset_landmark",
            "asset_place",
            "external_seen",
            "face_match",
            "watch_seen",
            "watch_baseline",
        ];
        let mut named: Vec<&str> = REBUILT.iter().chain(FED).chain(&stay).copied().collect();
        named.sort_unstable();
        assert_eq!(there, named);
    }
}

fn init(conn: &Connection) -> Result<()> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.execute_batch(include_str!("schema.sql"))?;
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}

impl Index {
    /// Create a new, empty index file. Fails if the file exists.
    /// With `bulk`, durability is traded for speed: meant for building a
    /// fresh file that is renamed into place only once complete.
    pub fn create(file: &IndexFile, bulk: bool) -> Result<Self> {
        if file.path().exists() {
            return Err(IndexError::Other(format!("{} already exists", file.path().display())));
        }
        let conn = file.connect(OpenFlags::default())?;
        if bulk {
            conn.pragma_update(None, "journal_mode", "OFF")?;
            conn.pragma_update(None, "synchronous", "OFF")?;
        } else {
            conn.pragma_update(None, "journal_mode", "WAL")?;
        }
        init(&conn)?;
        file.check_sealed()?;
        Ok(Self {
            conn,
            file: file.clone(),
        })
    }

    /// Open an existing index. `None` if there is no usable one (missing
    /// file, damaged file, one under another key or in the clear where there
    /// should be a key, or another schema version): the caller rebuilds.
    ///
    /// Without `durable` a commit is not flushed; a power loss can then leave
    /// the file damaged, which only costs a rebuild.
    pub fn open(file: &IndexFile, durable: bool) -> Result<Option<Self>> {
        if !file.path().exists() {
            return Ok(None);
        }
        let conn = file.connect(OpenFlags::default())?;
        let usable = (|| -> rusqlite::Result<bool> {
            let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            if version != SCHEMA_VERSION {
                return Ok(false);
            }
            conn.pragma_update(None, "journal_mode", "WAL")?;
            conn.pragma_update(None, "synchronous", if durable { "FULL" } else { "OFF" })?;
            conn.pragma_update(None, "foreign_keys", "ON")?;
            let check: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
            Ok(check == "ok")
        })();
        match usable {
            Ok(true) => Ok(Some(Self {
                conn,
                file: file.clone(),
            })),
            Ok(false) => Ok(None),
            Err(rusqlite::Error::SqliteFailure(e, _))
                if matches!(
                    e.code,
                    rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt
                ) =>
            {
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Open an existing index without writing to it. `None` as for [`open`].
    ///
    /// [`open`]: Self::open
    pub fn open_read_only(file: &IndexFile) -> Result<Option<Self>> {
        if !file.path().exists() {
            return Ok(None);
        }
        let conn = match file.connect(OpenFlags::SQLITE_OPEN_READ_ONLY) {
            Err(IndexError::Sqlite(rusqlite::Error::SqliteFailure(..))) => return Ok(None),
            conn => conn?,
        };
        match conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0)) {
            Ok(SCHEMA_VERSION) => Ok(Some(Self {
                conn,
                file: file.clone(),
            })),
            Ok(_) | Err(rusqlite::Error::SqliteFailure(..)) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn create_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        init(&conn)?;
        Ok(Self {
            conn,
            file: IndexFile::plain(":memory:"),
        })
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Run `f` in one transaction: committed if it returns `Ok`, rolled back
    /// otherwise.
    pub fn tx<T, E: From<IndexError>>(
        &self,
        f: impl FnOnce(&Connection) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        let tx = self.conn.unchecked_transaction().map_err(IndexError::from)?;
        let out = f(&tx)?;
        tx.commit().map_err(IndexError::from)?;
        Ok(out)
    }

    /// Take every row a rebuild makes from `fresh`, an index just built (under
    /// this one's key) and closed, in one transaction: a reader beside this connection sees the
    /// rows of before or those of after. What a rebuild leaves empty
    /// (`external_seen`, the watched folders, the places) stays. `opens` are the new opens
    /// of the feeds: no position given before can be continued.
    pub fn replace_from(&self, fresh: &Path, opens: &[(LibraryId, String)]) -> Result<()> {
        self.file.attach(&self.conn, fresh)?;
        let replaced = self.tx(|conn| -> Result<()> {
            conn.pragma_update(None, "defer_foreign_keys", "ON")?;
            for table in FED.iter().chain(REBUILT.iter().rev()) {
                conn.execute(&format!("DELETE FROM main.{table}"), [])?;
            }
            for table in REBUILT.iter().chain(&["feed_head", "feed_change"]) {
                conn.execute(&format!("INSERT INTO main.{table} SELECT * FROM fresh.{table}"), [])?;
            }
            for (lib, open_id) in opens {
                feed::open_feed(conn, lib, open_id)?;
            }
            Ok(())
        });
        let detached = self.conn.execute("DETACH DATABASE fresh", []);
        replaced?;
        detached?;
        Ok(())
    }

    /// Flush the write-ahead log into the main file and close.
    pub fn close(self) -> Result<()> {
        let _ = self.conn.pragma_update(None, "wal_checkpoint", "TRUNCATE");
        self.conn.close().map_err(|(_, e)| e)?;
        Ok(())
    }
}

// ---- libraries --------------------------------------------------------------

pub fn upsert_library(conn: &Connection, doc: &LibraryDoc) -> Result<()> {
    conn.execute(
        "INSERT INTO library (library_id, slug, name) VALUES (?1, ?2, ?3)
         ON CONFLICT (library_id) DO UPDATE SET slug = excluded.slug, name = excluded.name",
        params![doc.library_id.as_str(), doc.slug.as_str(), doc.name],
    )?;
    Ok(())
}

pub fn applied_seq(conn: &Connection, lib: &LibraryId) -> Result<u64> {
    let seq: Option<i64> = conn
        .query_row("SELECT applied_seq FROM library WHERE library_id = ?1", [lib.as_str()], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(seq.unwrap_or(0) as u64)
}

pub fn known_libraries(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT library_id FROM library ORDER BY library_id")?;
    let rows = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(rows)
}

// ---- sidecars ---------------------------------------------------------------

/// What happened to one sidecar on its way into the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PutOutcome {
    Stored,
    /// Another sidecar already claims this `asset_id`. The first one (in key
    /// order) wins; this one is left out and reported by `verify`.
    DuplicateAssetId {
        kept_key: String,
    },
    /// Some of its blobs have a content hash another asset already owns.
    DuplicateContent {
        hashes: Vec<String>,
    },
}

/// Write one sidecar's rows. Idempotent: writing the same sidecar again, or a
/// rewritten version of it, converges on the same rows. Nothing that belongs
/// to the journal (tags, albums, favourite, trash, user fields) is touched.
pub fn put_sidecar(conn: &Connection, lib: &LibraryId, key: &SidecarKey, file: &SidecarFile) -> Result<PutOutcome> {
    let sidecar = match file {
        SidecarFile::Stub(stub) => {
            conn.execute(
                "INSERT INTO asset_alias (alias_id, library_id, asset_id, sidecar_key) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (alias_id) DO UPDATE SET asset_id = excluded.asset_id, sidecar_key = excluded.sidecar_key",
                params![stub.asset_id.as_str(), lib.as_str(), stub.merged_into.as_str(), key.as_str()],
            )?;
            feed::stamp(conn, lib, ChangeKind::Asset, stub.asset_id.as_str())?;
            return Ok(PutOutcome::Stored);
        }
        SidecarFile::Asset(s) => s,
    };
    let id = sidecar.asset_id.as_str();
    let existing: Option<(String, String)> = conn
        .prepare_cached("SELECT library_id, sidecar_key FROM asset WHERE asset_id = ?1")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if let Some((existing_lib, existing_key)) = existing
        && (existing_lib != lib.as_str() || existing_key != key.as_str())
    {
        return Ok(PutOutcome::DuplicateAssetId { kept_key: existing_key });
    }

    let e = &sidecar.exif;
    conn.prepare_cached(
        "INSERT INTO asset (asset_id, library_id, sidecar_key, imported_at, sort_ts,
                            width, height, orientation, duration_ms, camera_make, camera_model,
                            content_identifier, rotation,
                            lens_model, focal_length_mm, focal_length_35mm, f_number, exposure_time, iso,
                            exposure_bias_ev)
         VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
         ON CONFLICT (asset_id) DO UPDATE SET
           imported_at = excluded.imported_at, width = excluded.width, height = excluded.height,
           orientation = excluded.orientation, duration_ms = excluded.duration_ms,
           camera_make = excluded.camera_make, camera_model = excluded.camera_model,
           content_identifier = excluded.content_identifier, rotation = excluded.rotation,
           lens_model = excluded.lens_model, focal_length_mm = excluded.focal_length_mm,
           focal_length_35mm = excluded.focal_length_35mm, f_number = excluded.f_number,
           exposure_time = excluded.exposure_time, iso = excluded.iso,
           exposure_bias_ev = excluded.exposure_bias_ev",
    )?
    .execute(params![
        id,
        lib.as_str(),
        key.as_str(),
        sidecar.imported_at.to_string(),
        e.width,
        e.height,
        e.orientation,
        e.duration_ms.map(|d| d as i64),
        e.camera_make,
        e.camera_model,
        e.content_identifier,
        e.rotation,
        e.exposure.lens_model,
        e.exposure.focal_length_mm,
        e.exposure.focal_length_35mm,
        e.exposure.f_number,
        e.exposure.exposure_time,
        e.exposure.iso,
        e.exposure.exposure_bias_ev,
    ])?;

    conn.prepare_cached("DELETE FROM blob WHERE asset_id = ?1")?.execute([id])?;
    let mut duplicates = Vec::new();
    for b in &sidecar.blobs {
        let inserted = conn
            .prepare_cached(
                "INSERT OR IGNORE INTO blob (library_id, content_hash, asset_id, role, locator, size, mime, original_name)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?
            .execute(params![
                lib.as_str(),
                b.content_hash.as_str(),
                id,
                b.role,
                b.locator.as_str(),
                b.size as i64,
                b.mime,
                b.original_name,
            ])?;
        if inserted == 0 {
            duplicates.push(b.content_hash.to_string());
        }
    }

    conn.prepare_cached("DELETE FROM asset_field WHERE asset_id = ?1 AND source = ?2")?
        .execute(params![id, source::EXIF])?;
    let put_field = |name: &str, value: serde_json::Value| -> Result<()> {
        conn.prepare_cached("INSERT INTO asset_field (asset_id, name, source, value) VALUES (?1, ?2, ?3, ?4)")?
            .execute(params![id, name, source::EXIF, value.to_string()])?;
        Ok(())
    };
    if let Some(local) = e.captured_local {
        let mut v = serde_json::json!({ "local": local });
        if let Some(offset) = e.captured_offset_min {
            v["offset_min"] = offset.into();
        }
        put_field(fotela_protocol::journal::field::CAPTURED, v)?;
    }
    if let Some(gps) = e.gps {
        put_field(
            fotela_protocol::journal::field::GPS,
            serde_json::json!({ "lat": gps.lat, "lon": gps.lon }),
        )?;
    }
    resolve_asset(conn, id)?;
    feed::stamp(conn, lib, ChangeKind::Asset, id)?;
    Ok(if duplicates.is_empty() {
        PutOutcome::Stored
    } else {
        PutOutcome::DuplicateContent { hashes: duplicates }
    })
}

/// The facts [`put_sidecar`] took from an asset's sidecar, whatever a person set since.
/// All but the altitude, which the index does not keep.
pub fn sidecar_facts(conn: &Connection, asset_id: &str) -> Result<Option<Exif>> {
    use fotela_protocol::journal::field;
    let Some(mut exif) = conn
        .prepare_cached(
            "SELECT width, height, orientation, duration_ms, camera_make, camera_model, content_identifier, rotation,
                    lens_model, focal_length_mm, focal_length_35mm, f_number, exposure_time, iso, exposure_bias_ev
             FROM asset WHERE asset_id = ?1",
        )?
        .query_row([asset_id], |r| {
            Ok(Exif {
                width: r.get(0)?,
                height: r.get(1)?,
                orientation: r.get(2)?,
                duration_ms: r.get::<_, Option<i64>>(3)?.map(|d| d as u64),
                camera_make: r.get(4)?,
                camera_model: r.get(5)?,
                content_identifier: r.get(6)?,
                rotation: r.get(7)?,
                exposure: Exposure {
                    lens_model: r.get(8)?,
                    focal_length_mm: r.get(9)?,
                    focal_length_35mm: r.get(10)?,
                    f_number: r.get(11)?,
                    exposure_time: r.get(12)?,
                    iso: r.get(13)?,
                    exposure_bias_ev: r.get(14)?,
                },
                ..Exif::default()
            })
        })
        .optional()?
    else {
        return Ok(None);
    };
    let field_of = |name: &str| -> Result<Option<serde_json::Value>> {
        let text: Option<String> = conn
            .prepare_cached("SELECT value FROM asset_field WHERE asset_id = ?1 AND name = ?2 AND source = ?3")?
            .query_row(params![asset_id, name, source::EXIF], |r| r.get(0))
            .optional()?;
        Ok(text.and_then(|t| serde_json::from_str(&t).ok()))
    };
    if let Some(v) = field_of(field::CAPTURED)? {
        exif.captured_local = v["local"].as_str().and_then(fotela_protocol::LocalDateTime::parse);
        exif.captured_offset_min = v["offset_min"].as_i64().map(|o| o as i32);
    }
    if let Some(v) = field_of(field::GPS)?
        && let (Some(lat), Some(lon)) = (v["lat"].as_f64(), v["lon"].as_f64())
    {
        exif.gps = Some(Gps { lat, lon, alt: None });
    }
    Ok(Some(exif))
}

/// Recompute an asset's effective values from its field layers.
/// Priority: user > EXIF (> ML, from P4).
pub fn resolve_asset(conn: &Connection, asset_id: &str) -> Result<()> {
    use fotela_protocol::journal::field;
    let mut stmt = conn
        .prepare_cached("SELECT name, value FROM asset_field WHERE asset_id = ?1 AND source IN (1, 2) ORDER BY name, source")?;
    // Ordered by source ascending, so a later row for the same name wins.
    let mut effective: std::collections::BTreeMap<String, serde_json::Value> = Default::default();
    let rows = stmt.query_map([asset_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (name, value) = row?;
        if let Ok(v) = serde_json::from_str(&value) {
            effective.insert(name, v);
        }
    }
    let imported_at: Option<String> = conn
        .prepare_cached("SELECT imported_at FROM asset WHERE asset_id = ?1")?
        .query_row([asset_id], |r| r.get(0))
        .optional()?;
    let Some(imported_at) = imported_at else { return Ok(()) };

    let captured = effective.get(field::CAPTURED);
    let local = captured
        .and_then(|c| c.get("local"))
        .and_then(|l| l.as_str())
        .and_then(fotela_protocol::LocalDateTime::parse);
    let offset = captured
        .and_then(|c| c.get("offset_min"))
        .and_then(|o| o.as_i64())
        .map(|o| o as i32);
    let sort_ts = match local {
        Some(l) => l.sort_millis(offset),
        None => Timestamp::parse(&imported_at).map(|t| t.unix_millis()).unwrap_or(0),
    };
    let gps = effective.get(field::GPS);
    let coordinate = |k: &str| gps.and_then(|g| g.get(k)).and_then(|v| v.as_f64());
    let string = |k: &str| effective.get(k).and_then(|v| v.as_str()).map(str::to_owned);

    conn.prepare_cached(
        "UPDATE asset SET captured_local = ?2, captured_offset = ?3, sort_ts = ?4, lat = ?5, lon = ?6,
                          title = ?7, description = ?8,
                          rating = ?9
         WHERE asset_id = ?1",
    )?
    .execute(params![
        asset_id,
        local.map(|l| l.to_string()),
        local.and(offset),
        sort_ts,
        coordinate("lat"),
        coordinate("lon"),
        string(field::TITLE),
        string(field::DESCRIPTION),
        effective.get(field::RATING).and_then(|v| v.as_i64()),
    ])?;
    Ok(())
}

// ---- lookups used by the import pipeline and by purge -----------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobRow {
    pub asset_id: String,
    pub locator: Locator,
    pub size: u64,
}

pub fn find_blob(conn: &Connection, lib: &LibraryId, hash: &ContentHash) -> Result<Option<BlobRow>> {
    Ok(conn
        .prepare_cached("SELECT asset_id, locator, size FROM blob WHERE library_id = ?1 AND content_hash = ?2")?
        .query_row(params![lib.as_str(), hash.as_str()], |r| {
            Ok(BlobRow {
                asset_id: r.get(0)?,
                locator: Locator::from_raw(r.get::<_, String>(1)?),
                size: r.get::<_, i64>(2)? as u64,
            })
        })
        .optional()?)
}

pub fn is_purged(conn: &Connection, lib: &LibraryId, hash: &ContentHash) -> Result<bool> {
    Ok(times_purged(conn, lib, hash)? > 0)
}

/// How many times the journal of `lib` purged this content.
pub fn times_purged(conn: &Connection, lib: &LibraryId, hash: &ContentHash) -> Result<u32> {
    Ok(conn
        .prepare_cached("SELECT times FROM purged WHERE library_id = ?1 AND content_hash = ?2")?
        .query_row(params![lib.as_str(), hash.as_str()], |r| r.get(0))
        .optional()?
        .unwrap_or(0))
}

/// Follow a merge alias, if `id` is one.
pub fn resolve_alias(conn: &Connection, lib: &LibraryId, id: &str) -> Result<String> {
    let mut current = id.to_owned();
    // Chains are short; the bound only guards against a cycle in bad data.
    for _ in 0..8 {
        let next: Option<String> = conn
            .prepare_cached("SELECT asset_id FROM asset_alias WHERE alias_id = ?1 AND library_id = ?2")?
            .query_row(params![current, lib.as_str()], |r| r.get(0))
            .optional()?;
        match next {
            Some(n) => current = n,
            None => break,
        }
    }
    Ok(current)
}

/// The files that make up one asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetFiles {
    pub asset_id: String,
    pub sidecar_key: SidecarKey,
    pub blobs: Vec<(ContentHash, Locator)>,
    /// Sidecar stubs of assets merged into this one.
    pub alias_keys: Vec<SidecarKey>,
}

pub fn asset_files(conn: &Connection, lib: &LibraryId, asset_id: &str) -> Result<Option<AssetFiles>> {
    let id = resolve_alias(conn, lib, asset_id)?;
    let key: Option<String> = conn
        .prepare_cached("SELECT sidecar_key FROM asset WHERE asset_id = ?1 AND library_id = ?2")?
        .query_row(params![id, lib.as_str()], |r| r.get(0))
        .optional()?;
    let Some(key) = key else { return Ok(None) };
    let mut stmt = conn.prepare_cached("SELECT content_hash, locator FROM blob WHERE asset_id = ?1 ORDER BY content_hash")?;
    let mut blobs = Vec::new();
    for row in stmt.query_map([&id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (hash, locator) = row?;
        let hash = ContentHash::parse(&hash).map_err(|e| IndexError::Other(e.to_string()))?;
        blobs.push((hash, Locator::from_raw(locator)));
    }
    let mut stmt = conn.prepare_cached("SELECT sidecar_key FROM asset_alias WHERE asset_id = ?1 ORDER BY sidecar_key")?;
    let alias_keys = stmt
        .query_map([&id], |r| r.get::<_, String>(0))?
        .map(|k| k.map(SidecarKey::from_raw))
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(AssetFiles {
        asset_id: id,
        sidecar_key: SidecarKey::from_raw(key),
        blobs,
        alias_keys,
    }))
}

// ---- what `scan` needs of an external library --------------------------------

/// What a file in an external library's folder looked like when `scan` last
/// read it in full. Not truth and not derived from truth: a cache that lets
/// the next scan skip the reading. It is in no other table's way and is left
/// out of the canonical dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub size: u64,
    pub modified_ns: i64,
    pub content_hash: ContentHash,
}

pub fn seen(conn: &Connection, lib: &LibraryId, locator: &Locator) -> Result<Option<Seen>> {
    let row: Option<(i64, i64, String)> = conn
        .prepare_cached("SELECT size, modified_ns, content_hash FROM external_seen WHERE library_id = ?1 AND locator = ?2")?
        .query_row(params![lib.as_str(), locator.as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let Some((size, modified_ns, hash)) = row else {
        return Ok(None);
    };
    Ok(Some(Seen {
        size: size as u64,
        modified_ns,
        content_hash: ContentHash::parse(&hash).map_err(|e| IndexError::Other(e.to_string()))?,
    }))
}

/// Remember a file, replacing what was remembered of it.
pub fn put_seen(conn: &Connection, lib: &LibraryId, locator: &Locator, seen: &Seen) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO external_seen (library_id, locator, size, modified_ns, content_hash) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (library_id, locator) DO UPDATE SET
           size = excluded.size, modified_ns = excluded.modified_ns, content_hash = excluded.content_hash",
    )?
    .execute(params![
        lib.as_str(),
        locator.as_str(),
        seen.size as i64,
        seen.modified_ns,
        seen.content_hash.as_str()
    ])?;
    Ok(())
}

/// Forget every file of the library whose locator is not in `keep`. Returns
/// how many were forgotten.
pub fn forget_seen_except(conn: &Connection, lib: &LibraryId, keep: &std::collections::HashSet<String>) -> Result<u64> {
    let known: Vec<String> = conn
        .prepare_cached("SELECT locator FROM external_seen WHERE library_id = ?1")?
        .query_map([lib.as_str()], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut forget = conn.prepare_cached("DELETE FROM external_seen WHERE library_id = ?1 AND locator = ?2")?;
    let mut forgotten = 0;
    for locator in known.iter().filter(|l| !keep.contains(*l)) {
        forgotten += forget.execute(params![lib.as_str(), locator])? as u64;
    }
    Ok(forgotten)
}

// ---- what the watcher needs of a watched folder ------------------------------

/// What became of a file in a watched folder when the watcher last dealt with
/// it. A cache like [`Seen`]: it lets the next look skip the file, and is left
/// out of the canonical dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchSeen {
    pub size: u64,
    pub modified_ns: i64,
    /// `imported`, `duplicate`, `skipped` or `failed`.
    pub outcome: String,
    /// Why, for a skipped or failed file.
    pub reason: Option<String>,
    pub content_hash: Option<ContentHash>,
}

/// Every file remembered for the watched folder `dir`, ordered by path.
pub fn watch_seen_all(conn: &Connection, dir: &str) -> Result<Vec<(String, WatchSeen)>> {
    type Row = (String, i64, i64, String, Option<String>, Option<String>);
    let rows: Vec<Row> = conn
        .prepare_cached(
            "SELECT path, size, modified_ns, outcome, reason, content_hash FROM watch_seen WHERE dir = ?1 ORDER BY path",
        )?
        .query_map([dir], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    rows.into_iter()
        .map(|(path, size, modified_ns, outcome, reason, hash)| {
            let content_hash = hash
                .map(|h| ContentHash::parse(&h).map_err(|e| IndexError::Other(e.to_string())))
                .transpose()?;
            Ok((
                path,
                WatchSeen {
                    size: size as u64,
                    modified_ns,
                    outcome,
                    reason,
                    content_hash,
                },
            ))
        })
        .collect()
}

/// Remember a file of a watched folder, replacing what was remembered of it.
pub fn put_watch_seen(conn: &Connection, dir: &str, path: &str, seen: &WatchSeen) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO watch_seen (dir, path, size, modified_ns, outcome, reason, content_hash) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (dir, path) DO UPDATE SET
           size = excluded.size, modified_ns = excluded.modified_ns, outcome = excluded.outcome,
           reason = excluded.reason, content_hash = excluded.content_hash",
    )?
    .execute(params![
        dir,
        path,
        seen.size as i64,
        seen.modified_ns,
        seen.outcome,
        seen.reason,
        seen.content_hash.as_ref().map(|h| h.as_str())
    ])?;
    Ok(())
}

/// Forget one file of a watched folder.
pub fn forget_watch_seen(conn: &Connection, dir: &str, path: &str) -> Result<()> {
    conn.prepare_cached("DELETE FROM watch_seen WHERE dir = ?1 AND path = ?2")?
        .execute(params![dir, path])?;
    Ok(())
}

/// Whether the watched folder `dir` was gone through completely since the
/// index was built.
pub fn watch_baseline(conn: &Connection, dir: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM watch_baseline WHERE dir = ?1")?
        .exists([dir])?)
}

/// Remember that the watched folder `dir` was gone through completely.
pub fn put_watch_baseline(conn: &Connection, dir: &str) -> Result<()> {
    conn.prepare_cached("INSERT OR IGNORE INTO watch_baseline (dir) VALUES (?1)")?
        .execute([dir])?;
    Ok(())
}

/// Forget everything remembered of a watched folder. Returns how many files
/// that was.
pub fn forget_watch_dir(conn: &Connection, dir: &str) -> Result<u64> {
    conn.execute("DELETE FROM watch_baseline WHERE dir = ?1", [dir])?;
    Ok(conn.execute("DELETE FROM watch_seen WHERE dir = ?1", [dir])? as u64)
}

/// One file of one asset, with where the asset's sidecar is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryBlob {
    pub asset_id: String,
    pub sidecar_key: SidecarKey,
    pub role: String,
    pub content_hash: ContentHash,
    pub locator: Locator,
    pub size: u64,
}

/// Whether a file of the library is at this locator.
pub fn locator_known(conn: &Connection, lib: &LibraryId, locator: &Locator) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM blob WHERE library_id = ?1 AND locator = ?2")?
        .exists(params![lib.as_str(), locator.as_str()])?)
}

/// Every blob of the library, ordered by content hash, then asset id.
pub fn library_blobs(conn: &Connection, lib: &LibraryId) -> Result<Vec<LibraryBlob>> {
    let mut stmt = conn.prepare_cached(
        "SELECT b.asset_id, a.sidecar_key, b.role, b.content_hash, b.locator, b.size
         FROM blob b JOIN asset a ON a.asset_id = b.asset_id
         WHERE b.library_id = ?1 ORDER BY b.content_hash, b.asset_id",
    )?;
    let rows = stmt.query_map([lib.as_str()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (asset_id, key, role, hash, locator, size) = row?;
        out.push(LibraryBlob {
            asset_id,
            sidecar_key: SidecarKey::from_raw(key),
            role,
            content_hash: ContentHash::parse(&hash).map_err(|e| IndexError::Other(e.to_string()))?,
            locator: Locator::from_raw(locator),
            size: size as u64,
        });
    }
    Ok(out)
}

/// The stub sidecars of assets merged into another: the merged asset's id and its stub's key.
pub fn library_aliases(conn: &Connection, lib: &LibraryId) -> Result<Vec<(String, SidecarKey)>> {
    let mut stmt =
        conn.prepare_cached("SELECT alias_id, sidecar_key FROM asset_alias WHERE library_id = ?1 ORDER BY alias_id")?;
    let rows = stmt.query_map([lib.as_str()], |r| {
        Ok((r.get(0)?, SidecarKey::from_raw(r.get::<_, String>(1)?)))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The ids of every asset of the library that carries the tag whose folded
/// form is `fold`, the ones in the trash included, sorted.
pub fn assets_carrying_tag(conn: &Connection, lib: &LibraryId, fold: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT x.asset_id FROM asset_tag x JOIN tag t ON t.tag_id = x.tag_id JOIN asset a ON a.asset_id = x.asset_id
         WHERE t.library_id = ?1 AND t.fold = ?2 AND a.library_id = ?1 ORDER BY x.asset_id",
    )?;
    let rows = stmt
        .query_map(params![lib.as_str(), fold], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// An asset that shares its content identifier with another: one half, or
/// what may be one half, of a Live Photo whose halves were imported apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub asset_id: String,
    /// As written in the file; assets are grouped without regard to case.
    pub content_identifier: String,
    pub primary_mime: String,
    /// How many files the asset has.
    pub blobs: u32,
    pub has_live_video: bool,
}

/// Every asset of the library outside the trash whose content identifier is
/// also carried by at least one other such asset, ordered by identifier
/// (without regard to case), then asset id. Which of them form a pair is the
/// caller's decision.
pub fn live_photo_candidates(conn: &Connection, lib: &LibraryId) -> Result<Vec<Candidate>> {
    let mut stmt = conn.prepare_cached(
        "SELECT a.asset_id, a.content_identifier,
                (SELECT b.mime FROM blob b WHERE b.asset_id = a.asset_id AND b.role = ?2),
                (SELECT count(*) FROM blob b WHERE b.asset_id = a.asset_id),
                EXISTS (SELECT 1 FROM blob b WHERE b.asset_id = a.asset_id AND b.role = ?3)
         FROM asset a
         WHERE a.library_id = ?1 AND a.trashed_at IS NULL AND a.content_identifier IS NOT NULL
           AND EXISTS (SELECT 1 FROM asset o
                       WHERE o.library_id = a.library_id AND o.content_identifier IS NOT NULL
                         AND upper(o.content_identifier) = upper(a.content_identifier)
                         AND o.trashed_at IS NULL AND o.asset_id <> a.asset_id)
         ORDER BY upper(a.content_identifier), a.asset_id",
    )?;
    let rows = stmt.query_map(
        params![
            lib.as_str(),
            fotela_protocol::sidecar::role::PRIMARY,
            fotela_protocol::sidecar::role::LIVE_VIDEO
        ],
        |r| {
            Ok(Candidate {
                asset_id: r.get(0)?,
                content_identifier: r.get(1)?,
                primary_mime: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                blobs: r.get(3)?,
                has_live_video: r.get(4)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn find_op(conn: &Connection, lib: &LibraryId, op_id: &str) -> Result<Option<u64>> {
    let seq: Option<i64> = conn
        .prepare_cached("SELECT seq FROM applied_op WHERE library_id = ?1 AND op_id = ?2")?
        .query_row(params![lib.as_str(), op_id], |r| r.get(0))
        .optional()?;
    Ok(seq.map(|s| s as u64))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Counts {
    pub assets: u64,
    pub trashed: u64,
    pub blobs: u64,
    pub bytes: u64,
    pub aliases: u64,
    pub albums: u64,
    pub applied_seq: u64,
}

pub fn counts(conn: &Connection, lib: &LibraryId) -> Result<Counts> {
    let one = |sql: &str| -> Result<u64> { Ok(conn.query_row(sql, [lib.as_str()], |r| r.get::<_, i64>(0))? as u64) };
    Ok(Counts {
        assets: one("SELECT count(*) FROM asset WHERE library_id = ?1")?,
        trashed: one("SELECT count(*) FROM asset WHERE library_id = ?1 AND trashed_at IS NOT NULL")?,
        blobs: one("SELECT count(*) FROM blob WHERE library_id = ?1")?,
        bytes: one("SELECT coalesce(sum(size), 0) FROM blob WHERE library_id = ?1")?,
        aliases: one("SELECT count(*) FROM asset_alias WHERE library_id = ?1")?,
        albums: one("SELECT count(*) FROM album WHERE library_id = ?1")?,
        applied_seq: applied_seq(conn, lib)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fotela_protocol::sidecar::role;
    use fotela_protocol::{AssetId, BlobEntry, Exif, Sidecar};

    fn lib() -> LibraryId {
        LibraryId::from_u128(7)
    }

    /// Put an asset in through `put_sidecar`: `files` are (role, mime).
    fn put(ix: &Index, library: &LibraryId, n: u8, identifier: Option<&str>, files: &[(&str, &str)]) -> String {
        let asset_id = AssetId::from_u128(u128::from(n));
        let sidecar = Sidecar {
            v: 1,
            asset_id: asset_id.clone(),
            imported_at: Timestamp::parse("2026-11-25T08:12:44Z").unwrap(),
            extractor: 3,
            blobs: files
                .iter()
                .enumerate()
                .map(|(i, (role, mime))| BlobEntry {
                    role: (*role).to_owned(),
                    content_hash: ContentHash::from_bytes(&[n * 8 + i as u8; 32]),
                    size: 1,
                    mime: (*mime).to_owned(),
                    locator: Locator::from_raw(format!("p:{n}-{i}")),
                    original_name: None,
                })
                .collect(),
            exif: Exif {
                content_identifier: identifier.map(str::to_owned),
                ..Default::default()
            },
            sources: Vec::new(),
            extra: Default::default(),
        };
        let key = SidecarKey::from_raw(format!("{n}.json"));
        let outcome = put_sidecar(ix.conn(), library, &key, &SidecarFile::Asset(Box::new(sidecar))).unwrap();
        assert_eq!(outcome, PutOutcome::Stored);
        asset_id.to_string()
    }

    fn index() -> Index {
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

    const PICTURE: &[(&str, &str)] = &[(role::PRIMARY, "image/heic")];
    const VIDEO: &[(&str, &str)] = &[(role::PRIMARY, "video/quicktime")];
    const LIVE: &[(&str, &str)] = &[(role::PRIMARY, "image/heic"), (role::LIVE_VIDEO, "video/quicktime")];
    const A: &str = "5A1B2C3D-0000-4000-8000-00000000000A";
    const B: &str = "5A1B2C3D-0000-4000-8000-00000000000B";
    const C: &str = "5A1B2C3D-0000-4000-8000-00000000000C";

    #[test]
    fn the_identifier_of_a_sidecar_is_a_column_and_follows_a_rewritten_sidecar() {
        let ix = index();
        let id = put(&ix, &lib(), 1, Some(A), PICTURE);
        let read = || -> Option<String> {
            ix.conn()
                .query_row("SELECT content_identifier FROM asset WHERE asset_id = ?1", [&id], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        assert_eq!(read().as_deref(), Some(A));
        assert!(dump(ix.conn()).unwrap().contains(A));
        put(&ix, &lib(), 1, None, PICTURE);
        assert_eq!(read(), None);
    }

    #[test]
    fn assets_sharing_an_identifier_are_listed_with_what_they_are() {
        let ix = index();
        // A: a picture and a video. B: two pictures and a video, one of the
        // pictures already with a video. C: carried by one asset only.
        let a_picture = put(&ix, &lib(), 1, Some(A), PICTURE);
        let a_video = put(&ix, &lib(), 2, Some(A), VIDEO);
        let b_live = put(&ix, &lib(), 3, Some(B), LIVE);
        let b_picture = put(&ix, &lib(), 4, Some(B), PICTURE);
        let b_video = put(&ix, &lib(), 5, Some(B), VIDEO);
        put(&ix, &lib(), 6, Some(C), PICTURE);
        put(&ix, &lib(), 7, None, PICTURE);
        put(&ix, &lib(), 8, None, VIDEO);
        // The same identifier in another library is another library's business.
        put(&ix, &LibraryId::from_u128(8), 9, Some(C), VIDEO);

        let found = live_photo_candidates(ix.conn(), &lib()).unwrap();
        let brief: Vec<(&str, &str, &str, u32, bool)> = found
            .iter()
            .map(|c| {
                (
                    c.asset_id.as_str(),
                    c.content_identifier.as_str(),
                    c.primary_mime.as_str(),
                    c.blobs,
                    c.has_live_video,
                )
            })
            .collect();
        assert_eq!(
            brief,
            [
                (a_picture.as_str(), A, "image/heic", 1, false),
                (a_video.as_str(), A, "video/quicktime", 1, false),
                (b_live.as_str(), B, "image/heic", 2, true),
                (b_picture.as_str(), B, "image/heic", 1, false),
                (b_video.as_str(), B, "video/quicktime", 1, false),
            ]
        );
        assert_eq!(live_photo_candidates(ix.conn(), &LibraryId::from_u128(8)).unwrap(), []);
    }

    #[test]
    fn an_asset_in_the_trash_is_not_a_candidate_and_does_not_make_another_one() {
        let ix = index();
        let picture = put(&ix, &lib(), 1, Some(A), PICTURE);
        let video = put(&ix, &lib(), 2, Some(A), VIDEO);
        assert_eq!(live_photo_candidates(ix.conn(), &lib()).unwrap().len(), 2);
        ix.conn()
            .execute(
                "UPDATE asset SET trashed_at = '2026-02-01T00:00:00Z' WHERE asset_id = ?1",
                [&video],
            )
            .unwrap();
        assert_eq!(live_photo_candidates(ix.conn(), &lib()).unwrap(), []);
        // A third one makes a pair with the picture again, not with the trashed video.
        let other = put(&ix, &lib(), 3, Some(A), VIDEO);
        let ids: Vec<String> = live_photo_candidates(ix.conn(), &lib())
            .unwrap()
            .into_iter()
            .map(|c| c.asset_id)
            .collect();
        assert_eq!(ids, [picture, other]);
    }

    #[test]
    fn identifiers_differing_only_in_case_are_the_same() {
        let ix = index();
        let lower = A.to_lowercase();
        put(&ix, &lib(), 1, Some(A), PICTURE);
        put(&ix, &lib(), 2, Some(&lower), VIDEO);
        let found = live_photo_candidates(ix.conn(), &lib()).unwrap();
        let written: Vec<&str> = found.iter().map(|c| c.content_identifier.as_str()).collect();
        assert_eq!(written, [A, lower.as_str()], "each as its file has it");
    }

    fn sighting(size: u64, modified_ns: i64, byte: u8) -> Seen {
        Seen {
            size,
            modified_ns,
            content_hash: ContentHash::from_bytes(&[byte; 32]),
        }
    }

    #[test]
    fn what_was_seen_reads_back_and_is_replaced_by_a_newer_sighting() {
        let ix = index();
        let at = Locator::from_raw("x:1:Trips/a.jpg");
        assert_eq!(seen(ix.conn(), &lib(), &at).unwrap(), None);
        put_seen(ix.conn(), &lib(), &at, &sighting(10, 1_000, 1)).unwrap();
        assert_eq!(seen(ix.conn(), &lib(), &at).unwrap(), Some(sighting(10, 1_000, 1)));
        put_seen(ix.conn(), &lib(), &at, &sighting(12, 2_000, 2)).unwrap();
        assert_eq!(seen(ix.conn(), &lib(), &at).unwrap(), Some(sighting(12, 2_000, 2)));
        // The same path in another library is another file.
        assert_eq!(seen(ix.conn(), &LibraryId::from_u128(8), &at).unwrap(), None);
    }

    #[test]
    fn forgetting_keeps_only_the_named_files() {
        let ix = index();
        let other = LibraryId::from_u128(8);
        for name in ["a", "b", "c"] {
            let at = Locator::from_raw(format!("x:1:{name}.jpg"));
            put_seen(ix.conn(), &lib(), &at, &sighting(1, 1, 1)).unwrap();
            put_seen(ix.conn(), &other, &at, &sighting(1, 1, 1)).unwrap();
        }
        let keep: std::collections::HashSet<String> = ["x:1:b.jpg".to_owned()].into();
        assert_eq!(forget_seen_except(ix.conn(), &lib(), &keep).unwrap(), 2);
        let left = |library: &LibraryId| -> Vec<bool> {
            ["a", "b", "c"]
                .iter()
                .map(|n| {
                    seen(ix.conn(), library, &Locator::from_raw(format!("x:1:{n}.jpg")))
                        .unwrap()
                        .is_some()
                })
                .collect()
        };
        assert_eq!(left(&lib()), [false, true, false]);
        assert_eq!(left(&other), [true, true, true], "another library is not touched");
        assert_eq!(forget_seen_except(ix.conn(), &lib(), &keep).unwrap(), 0);
    }

    #[test]
    fn what_scan_has_seen_is_not_in_the_canonical_dump() {
        let ix = index();
        put(&ix, &lib(), 1, None, PICTURE);
        let before = dump(ix.conn()).unwrap();
        put_seen(ix.conn(), &lib(), &Locator::from_raw("x:1:a.jpg"), &sighting(10, 1_000, 1)).unwrap();
        assert_eq!(dump(ix.conn()).unwrap(), before);
    }

    fn watched(size: u64, outcome: &str, reason: Option<&str>, hash: Option<u8>) -> WatchSeen {
        WatchSeen {
            size,
            modified_ns: 7,
            outcome: outcome.into(),
            reason: reason.map(str::to_owned),
            content_hash: hash.map(|n| sighting(1, 1, n).content_hash),
        }
    }

    #[test]
    fn what_the_watcher_saw_reads_back_and_is_replaced() {
        let ix = index();
        let c = ix.conn();
        put_watch_seen(
            c,
            "/phone",
            "b.txt",
            &watched(3, "skipped", Some("not a photo or video"), None),
        )
        .unwrap();
        put_watch_seen(c, "/phone", "a.jpg", &watched(10, "failed", Some("cannot be opened"), None)).unwrap();
        put_watch_seen(c, "/phone", "a.jpg", &watched(11, "imported", None, Some(1))).unwrap();
        assert_eq!(
            watch_seen_all(c, "/phone").unwrap(),
            [
                ("a.jpg".to_owned(), watched(11, "imported", None, Some(1))),
                ("b.txt".to_owned(), watched(3, "skipped", Some("not a photo or video"), None)),
            ]
        );
        forget_watch_seen(c, "/phone", "a.jpg").unwrap();
        assert_eq!(watch_seen_all(c, "/phone").unwrap().len(), 1);
    }

    #[test]
    fn forgetting_a_folder_forgets_only_that_folder() {
        let ix = index();
        let c = ix.conn();
        put_watch_seen(c, "/phone", "a.jpg", &watched(1, "imported", None, Some(1))).unwrap();
        put_watch_seen(c, "/phone", "b.jpg", &watched(1, "duplicate", None, Some(1))).unwrap();
        put_watch_seen(c, "/phone2", "a.jpg", &watched(1, "imported", None, Some(1))).unwrap();
        assert_eq!(forget_watch_dir(c, "/phone").unwrap(), 2);
        assert!(watch_seen_all(c, "/phone").unwrap().is_empty());
        assert_eq!(watch_seen_all(c, "/phone2").unwrap().len(), 1);
    }

    #[test]
    fn what_the_watcher_saw_is_not_in_the_canonical_dump() {
        let ix = index();
        put(&ix, &lib(), 1, None, PICTURE);
        let before = dump(ix.conn()).unwrap();
        put_watch_seen(ix.conn(), "/phone", "a.jpg", &watched(1, "imported", None, Some(1))).unwrap();
        assert_eq!(dump(ix.conn()).unwrap(), before);
    }

    #[test]
    fn library_blobs_lists_every_blob_of_that_library_only() {
        let ix = index();
        let live = put(&ix, &lib(), 2, None, LIVE);
        let picture = put(&ix, &lib(), 1, None, PICTURE);
        put(&ix, &LibraryId::from_u128(8), 3, None, PICTURE);
        let found: Vec<(String, String, String, String, u64)> = library_blobs(ix.conn(), &lib())
            .unwrap()
            .into_iter()
            .map(|b| (b.asset_id, b.sidecar_key.to_string(), b.role, b.locator.to_string(), b.size))
            .collect();
        let row = |id: &str, key: &str, role: &str, at: &str| (id.to_owned(), key.to_owned(), role.to_owned(), at.to_owned(), 1);
        assert_eq!(
            found,
            [
                row(&picture, "1.json", role::PRIMARY, "p:1-0"),
                row(&live, "2.json", role::PRIMARY, "p:2-0"),
                row(&live, "2.json", role::LIVE_VIDEO, "p:2-1"),
            ],
            "ordered by content hash"
        );
    }

    #[test]
    fn a_trashed_asset_still_counts_as_carrying_its_tag() {
        let ix = index();
        let kept = put(&ix, &lib(), 1, None, PICTURE);
        let trashed = put(&ix, &lib(), 2, None, PICTURE);
        let untagged = put(&ix, &lib(), 3, None, PICTURE);
        let elsewhere = put(&ix, &LibraryId::from_u128(8), 4, None, PICTURE);
        let conn = ix.conn();
        for (tag_id, library) in [(1, lib()), (2, LibraryId::from_u128(8))] {
            conn.execute(
                "INSERT INTO tag (tag_id, library_id, name, fold) VALUES (?1, ?2, 'Original Missing', 'original missing')",
                params![tag_id, library.as_str()],
            )
            .unwrap();
        }
        for (asset, tag_id) in [(&kept, 1), (&trashed, 1), (&elsewhere, 2)] {
            conn.execute(
                "INSERT INTO asset_tag (asset_id, tag_id, source) VALUES (?1, ?2, ?3)",
                params![asset, tag_id, source::USER],
            )
            .unwrap();
        }
        conn.execute(
            "UPDATE asset SET trashed_at = '2026-02-01T00:00:00Z' WHERE asset_id = ?1",
            [&trashed],
        )
        .unwrap();
        assert_eq!(
            assets_carrying_tag(conn, &lib(), "original missing").unwrap(),
            [kept, trashed]
        );
        assert_eq!(
            assets_carrying_tag(conn, &lib(), "another tag").unwrap(),
            Vec::<String>::new()
        );
        let _ = untagged;
    }
}

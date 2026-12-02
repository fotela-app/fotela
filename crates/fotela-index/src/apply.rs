//! The single place where a journal record changes the index.

use crate::feed::{ChangeKind, stamp};
use crate::{IndexError, Result, resolve_alias, resolve_asset, source};
use fotela_protocol::journal::field;
use fotela_protocol::{LibraryId, LocalDateTime, Op, Record};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

/// What applying one record did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Applied {
    /// The operation name is not one this build knows. Skipped, not an error:
    /// an older program must be able to read a newer journal.
    pub unknown_op: bool,
    /// The arguments did not have the shape the operation requires.
    pub invalid: bool,
    /// References to assets or albums that do not exist (any more).
    pub skipped_refs: u32,
}

impl std::ops::AddAssign for Applied {
    fn add_assign(&mut self, other: Self) {
        self.unknown_op |= other.unknown_op;
        self.invalid |= other.invalid;
        self.skipped_refs += other.skipped_refs;
    }
}

/// Check and normalise the value of a `field.set`. `None` if it is not valid
/// for that field.
pub fn parse_field_value(name: &str, value: &Value) -> Option<Value> {
    match name {
        field::TITLE | field::DESCRIPTION => value.as_str().map(|s| json!(s)),
        field::CAPTURED => {
            let local = LocalDateTime::parse(value.get("local")?.as_str()?)?;
            match value.get("offset_min") {
                None | Some(Value::Null) => Some(json!({ "local": local })),
                Some(o) => {
                    let o = o.as_i64().filter(|o| (-14 * 60..=14 * 60).contains(o))?;
                    Some(json!({ "local": local, "offset_min": o }))
                }
            }
        }
        field::GPS => {
            let lat = value.get("lat")?.as_f64().filter(|v| v.abs() <= 90.0)?;
            let lon = value.get("lon")?.as_f64().filter(|v| v.abs() <= 180.0)?;
            Some(json!({ "lat": lat, "lon": lon }))
        }
        _ => None,
    }
}

fn fold_tag(tag: &str) -> Option<(String, String)> {
    let name = tag.trim();
    if name.is_empty() || name.len() > 256 {
        None
    } else {
        Some((name.to_owned(), name.to_lowercase()))
    }
}

fn valid_album_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// The id of an existing asset of this library that `id` denotes, following
/// merge aliases.
fn existing_asset(conn: &Connection, lib: &LibraryId, id: &str) -> Result<Option<String>> {
    let id = resolve_alias(conn, lib, id)?;
    let found = conn
        .prepare_cached("SELECT 1 FROM asset WHERE asset_id = ?1 AND library_id = ?2")?
        .exists(params![id, lib.as_str()])?;
    Ok(found.then_some(id))
}

fn album_exists(conn: &Connection, lib: &LibraryId, id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM album WHERE album_id = ?1 AND library_id = ?2")?
        .exists(params![id, lib.as_str()])?)
}

/// The ids among `ids` that denote no asset of this library, in the order
/// given. An id merged into another (an alias) denotes that one: it is present.
pub fn missing_assets(conn: &Connection, lib: &LibraryId, ids: &[String]) -> Result<Vec<String>> {
    let mut missing = Vec::new();
    for id in ids {
        if existing_asset(conn, lib, id)?.is_none() {
            missing.push(id.clone());
        }
    }
    Ok(missing)
}

/// Would a live submission of `op` make sense right now? Replay is lenient
/// (it skips what it cannot apply); the live path refuses up front so that
/// the journal does not collect operations that never did anything.
pub fn validate_op(conn: &Connection, lib: &LibraryId, op: &Op) -> Result<std::result::Result<(), String>> {
    for asset in op.assets() {
        if existing_asset(conn, lib, asset)?.is_none() {
            return Ok(Err(format!("no asset {asset} in this library")));
        }
    }
    let need_album = |id: &str| -> Result<std::result::Result<(), String>> {
        Ok(if album_exists(conn, lib, id)? {
            Ok(())
        } else {
            Err(format!("no album {id} in this library"))
        })
    };
    Ok(match op {
        Op::TagAdd { tag, assets } | Op::TagRemove { tag, assets } => {
            if fold_tag(tag).is_none() {
                Err("a tag must be 1 to 256 bytes long".into())
            } else if assets.is_empty() {
                Err("no assets given".into())
            } else {
                Ok(())
            }
        }
        Op::AlbumCreate { album_id, title } => {
            if !valid_album_id(album_id) {
                Err("album_id must be 1 to 64 characters of [A-Za-z0-9_-]".into())
            } else if title.trim().is_empty() {
                Err("an album needs a title".into())
            } else if conn
                .prepare_cached("SELECT 1 FROM album WHERE album_id = ?1")?
                .exists([album_id])?
            {
                Err(format!("album {album_id} already exists"))
            } else {
                Ok(())
            }
        }
        Op::AlbumRename { album_id, title } => {
            if title.trim().is_empty() {
                Err("an album needs a title".into())
            } else {
                need_album(album_id)?
            }
        }
        Op::AlbumDelete { album_id } | Op::AlbumAdd { album_id, .. } | Op::AlbumRemove { album_id, .. } => need_album(album_id)?,
        Op::FieldSet { name, value, .. } => {
            if parse_field_value(name, value).is_some() {
                Ok(())
            } else {
                Err(format!("invalid value for field {name:?}"))
            }
        }
        Op::FieldClear { name, .. } => {
            if field::ALL.contains(&name.as_str()) {
                Ok(())
            } else {
                Err(format!("unknown field {name:?}"))
            }
        }
        Op::FavoriteSet { .. } | Op::AssetTrash { .. } | Op::AssetRestore { .. } | Op::AssetPurge { .. } => Ok(()),
    })
}

/// Apply one journal record and advance the library's `applied_seq`.
/// Idempotent: applying the same record twice leaves the same rows.
pub fn apply_record(conn: &Connection, lib: &LibraryId, record: &Record) -> Result<Applied> {
    let mut out = Applied::default();
    match record.parsed_op() {
        Ok(Some(op)) => apply_op(conn, lib, record, &op, &mut out)?,
        Ok(None) => out.unknown_op = true,
        Err(_) => out.invalid = true,
    }
    conn.prepare_cached(
        "INSERT INTO applied_op (library_id, op_id, seq) VALUES (?1, ?2, ?3)
         ON CONFLICT (library_id, op_id) DO UPDATE SET seq = excluded.seq",
    )?
    .execute(params![lib.as_str(), record.op_id, record.seq as i64])?;
    let updated = conn
        .prepare_cached("UPDATE library SET applied_seq = ?2 WHERE library_id = ?1")?
        .execute(params![lib.as_str(), record.seq as i64])?;
    if updated != 1 {
        return Err(IndexError::Other(format!("library {lib} is not in the index")));
    }
    Ok(out)
}

/// Forget idempotency keys older than the last `window` records. A function
/// of `applied_seq` only, so a rebuilt index ends up with the same set.
pub fn prune_ops(conn: &Connection, lib: &LibraryId, window: u64) -> Result<()> {
    let seq = crate::applied_seq(conn, lib)?;
    conn.execute(
        "DELETE FROM applied_op WHERE library_id = ?1 AND seq <= ?2",
        params![lib.as_str(), seq.saturating_sub(window) as i64],
    )?;
    Ok(())
}

fn apply_op(conn: &Connection, lib: &LibraryId, record: &Record, op: &Op, out: &mut Applied) -> Result<()> {
    // Resolve the assets an operation names; count the ones that are gone.
    // Every asset an operation touches is touched through here, and stamped.
    let each_asset = |ids: &[String], out: &mut Applied, f: &mut dyn FnMut(&str) -> Result<()>| -> Result<()> {
        for id in ids {
            match existing_asset(conn, lib, id)? {
                Some(id) => {
                    f(&id)?;
                    stamp(conn, lib, ChangeKind::Asset, &id)?;
                }
                None => out.skipped_refs += 1,
            }
        }
        Ok(())
    };

    match op {
        Op::TagAdd { assets, tag } => {
            let Some((name, fold)) = fold_tag(tag) else {
                out.invalid = true;
                return Ok(());
            };
            // The tag row is created even if none of the assets exists, so
            // that its display name (first spelling seen) does not depend on
            // which assets were purged later.
            conn.prepare_cached("INSERT OR IGNORE INTO tag (library_id, name, fold) VALUES (?1, ?2, ?3)")?
                .execute(params![lib.as_str(), name, fold])?;
            let tag_id: i64 = conn
                .prepare_cached("SELECT tag_id FROM tag WHERE library_id = ?1 AND fold = ?2")?
                .query_row(params![lib.as_str(), fold], |r| r.get(0))?;
            each_asset(assets, out, &mut |id| {
                conn.prepare_cached("INSERT OR IGNORE INTO asset_tag (asset_id, tag_id, source) VALUES (?1, ?2, ?3)")?
                    .execute(params![id, tag_id, source::USER])?;
                Ok(())
            })?;
        }
        Op::TagRemove { assets, tag } => {
            let Some((_, fold)) = fold_tag(tag) else {
                out.invalid = true;
                return Ok(());
            };
            let tag_id: Option<i64> = conn
                .prepare_cached("SELECT tag_id FROM tag WHERE library_id = ?1 AND fold = ?2")?
                .query_row(params![lib.as_str(), fold], |r| r.get(0))
                .optional()?;
            each_asset(assets, out, &mut |id| {
                if let Some(tag_id) = tag_id {
                    conn.prepare_cached("DELETE FROM asset_tag WHERE asset_id = ?1 AND tag_id = ?2")?
                        .execute(params![id, tag_id])?;
                }
                Ok(())
            })?;
        }
        Op::FavoriteSet { assets, value } => each_asset(assets, out, &mut |id| {
            conn.prepare_cached("UPDATE asset SET favorite = ?2 WHERE asset_id = ?1")?
                .execute(params![id, *value as i64])?;
            Ok(())
        })?,
        Op::AlbumCreate { album_id, title } => {
            if !valid_album_id(album_id) {
                out.invalid = true;
                return Ok(());
            }
            // First creation wins; an id is never reused across libraries.
            let n = conn
                .prepare_cached("INSERT OR IGNORE INTO album (album_id, library_id, title) VALUES (?1, ?2, ?3)")?
                .execute(params![album_id, lib.as_str(), title])?;
            if n > 0 {
                stamp(conn, lib, ChangeKind::Album, album_id)?;
            }
        }
        Op::AlbumRename { album_id, title } => {
            let n = conn
                .prepare_cached("UPDATE album SET title = ?3 WHERE album_id = ?1 AND library_id = ?2")?
                .execute(params![album_id, lib.as_str(), title])?;
            out.skipped_refs += u32::from(n == 0);
            if n > 0 {
                stamp(conn, lib, ChangeKind::Album, album_id)?;
            }
        }
        Op::AlbumDelete { album_id } => {
            // Its assets stop being in it, which the cascade does not say.
            let members: Vec<String> = conn
                .prepare_cached(
                    "SELECT m.asset_id FROM album_asset m JOIN album a USING (album_id)
                     WHERE a.album_id = ?1 AND a.library_id = ?2 ORDER BY m.asset_id",
                )?
                .query_map(params![album_id, lib.as_str()], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let n = conn
                .prepare_cached("DELETE FROM album WHERE album_id = ?1 AND library_id = ?2")?
                .execute(params![album_id, lib.as_str()])?;
            out.skipped_refs += u32::from(n == 0);
            if n > 0 {
                stamp(conn, lib, ChangeKind::Album, album_id)?;
            }
            for id in members {
                stamp(conn, lib, ChangeKind::Asset, &id)?;
            }
        }
        Op::AlbumAdd { album_id, assets } => {
            if !album_exists(conn, lib, album_id)? {
                out.skipped_refs += 1;
                return Ok(());
            }
            each_asset(assets, out, &mut |id| {
                conn.prepare_cached("INSERT OR IGNORE INTO album_asset (album_id, asset_id) VALUES (?1, ?2)")?
                    .execute(params![album_id, id])?;
                Ok(())
            })?;
        }
        Op::AlbumRemove { album_id, assets } => {
            if !album_exists(conn, lib, album_id)? {
                out.skipped_refs += 1;
                return Ok(());
            }
            each_asset(assets, out, &mut |id| {
                conn.prepare_cached("DELETE FROM album_asset WHERE album_id = ?1 AND asset_id = ?2")?
                    .execute(params![album_id, id])?;
                Ok(())
            })?;
        }
        Op::FieldSet { asset, name, value } => {
            let Some(value) = parse_field_value(name, value) else {
                out.invalid = true;
                return Ok(());
            };
            each_asset(std::slice::from_ref(asset), out, &mut |id| {
                conn.prepare_cached(
                    "INSERT INTO asset_field (asset_id, name, source, value) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (asset_id, name, source) DO UPDATE SET value = excluded.value",
                )?
                .execute(params![id, name, source::USER, value.to_string()])?;
                resolve_asset(conn, id)
            })?;
        }
        Op::FieldClear { asset, name } => each_asset(std::slice::from_ref(asset), out, &mut |id| {
            conn.prepare_cached("DELETE FROM asset_field WHERE asset_id = ?1 AND name = ?2 AND source = ?3")?
                .execute(params![id, name, source::USER])?;
            resolve_asset(conn, id)
        })?,
        Op::AssetTrash { assets } => {
            let at = record.ts.to_string();
            each_asset(assets, out, &mut |id| {
                // Trashing something already in the trash keeps the first date.
                conn.prepare_cached("UPDATE asset SET trashed_at = ?2 WHERE asset_id = ?1 AND trashed_at IS NULL")?
                    .execute(params![id, at])?;
                Ok(())
            })?;
        }
        Op::AssetRestore { assets } => each_asset(assets, out, &mut |id| {
            conn.prepare_cached("UPDATE asset SET trashed_at = NULL WHERE asset_id = ?1")?
                .execute([id])?;
            Ok(())
        })?,
        Op::AssetPurge { asset, content_hashes } => {
            // The hashes are recorded whether or not the asset is still
            // there: after a rebuild its sidecar is already gone.
            for hash in content_hashes {
                conn.prepare_cached("INSERT OR IGNORE INTO purged (library_id, content_hash) VALUES (?1, ?2)")?
                    .execute(params![lib.as_str(), hash.as_str()])?;
            }
            each_asset(std::slice::from_ref(asset), out, &mut |id| {
                conn.prepare_cached("DELETE FROM asset_alias WHERE asset_id = ?1")?
                    .execute([id])?;
                conn.prepare_cached("DELETE FROM asset WHERE asset_id = ?1")?.execute([id])?;
                Ok(())
            })?;
        }
    }
    Ok(())
}

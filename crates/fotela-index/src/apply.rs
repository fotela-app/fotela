//! The single place where a journal record changes the index.

use crate::feed::{ChangeKind, stamp};
use crate::{IndexError, Result, Verdict, brought, resolve_alias, resolve_asset, source};
use fotela_protocol::journal::{FaceRef, field, valid_id};
use fotela_protocol::{AccountId, GroupId, LibraryId, LocalDateTime, Op, Record};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// What applying one record did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Applied {
    /// The operation name is not one this build knows. Skipped, not an error:
    /// an older program must be able to read a newer journal.
    pub unknown_op: bool,
    /// The arguments did not have the shape the operation requires.
    pub invalid: bool,
    /// References to assets, albums or people that do not exist (any more).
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
        // An integer: 4.0 and "4" are not ratings.
        field::RATING => value.as_u64().filter(|r| (1..=5).contains(r)).map(Value::from),
        _ => None,
    }
}

pub(crate) fn fold_tag(tag: &str) -> Option<(String, String)> {
    let name = tag.trim();
    if name.is_empty() || name.len() > 256 {
        None
    } else {
        Some((name.to_owned(), name.to_lowercase()))
    }
}

/// The id of an existing asset of this library that `id` denotes, following
/// merge aliases.
pub(crate) fn existing_asset(conn: &Connection, lib: &LibraryId, id: &str) -> Result<Option<String>> {
    let id = resolve_alias(conn, lib, id)?;
    let found = conn
        .prepare_cached("SELECT 1 FROM asset WHERE asset_id = ?1 AND library_id = ?2")?
        .exists(params![id, lib.as_str()])?;
    Ok(found.then_some(id))
}

/// The only level an album grant may carry so far.
const READER: &str = "reader";

/// The grantee kinds of `album_grant`.
const ACCOUNT: &str = "account";
const GROUP: &str = "group";

/// Give an album grant; one given before keeps the time it was first given.
fn grant(conn: &Connection, album_id: &str, kind: &str, grantee: &str, level: &str, record: &Record) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO album_grant (album_id, kind, grantee, level, granted_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (album_id, kind, grantee) DO UPDATE SET level = excluded.level",
    )?
    .execute(params![album_id, kind, grantee, level, record.ts.to_string()])?;
    Ok(())
}

fn revoke(conn: &Connection, album_id: &str, kind: &str, grantee: &str) -> Result<()> {
    conn.prepare_cached("DELETE FROM album_grant WHERE album_id = ?1 AND kind = ?2 AND grantee = ?3")?
        .execute(params![album_id, kind, grantee])?;
    Ok(())
}

/// Record who changed an album, and when: the record's actor and time.
fn changed(conn: &Connection, lib: &LibraryId, album_id: &str, record: &Record) -> Result<usize> {
    Ok(conn
        .prepare_cached("UPDATE album SET changed_at = ?3, changed_by = ?4 WHERE album_id = ?1 AND library_id = ?2")?
        .execute(params![album_id, lib.as_str(), record.ts.to_string(), record.actor])?)
}

fn album_exists(conn: &Connection, lib: &LibraryId, id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM album WHERE album_id = ?1 AND library_id = ?2")?
        .exists(params![id, lib.as_str()])?)
}

/// The person of this library that `id` stands for, following a merge.
/// An alias always names a person (never another alias), so one step is all.
fn existing_person(conn: &Connection, lib: &LibraryId, id: &str) -> Result<Option<String>> {
    let id: String = conn
        .prepare_cached("SELECT to_id FROM person_alias WHERE from_id = ?1")?
        .query_row([id], |r| r.get(0))
        .optional()?
        .unwrap_or_else(|| id.to_owned());
    let found = conn
        .prepare_cached("SELECT 1 FROM person WHERE person_id = ?1 AND library_id = ?2")?
        .exists(params![id, lib.as_str()])?;
    Ok(found.then_some(id))
}

/// Whether `id` is taken in any library: a person, or a person merged into another.
fn person_id_taken(conn: &Connection, id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM person WHERE person_id = ?1 UNION ALL SELECT 1 FROM person_alias WHERE from_id = ?1")?
        .exists([id])?)
}

/// Record who changed a person, and when: the record's actor and time.
fn person_changed(conn: &Connection, person_id: &str, record: &Record) -> Result<()> {
    conn.prepare_cached("UPDATE person SET changed_at = ?2, changed_by = ?3 WHERE person_id = ?1")?
        .execute(params![person_id, record.ts.to_string(), record.actor])?;
    Ok(())
}

/// Ends the skip of one face, if it has one: it was decided about since.
fn unskip(conn: &Connection, asset_id: &str, [x, y, w, h]: [u16; 4]) -> Result<()> {
    conn.prepare_cached("DELETE FROM face_skipped WHERE asset_id = ?1 AND x = ?2 AND y = ?3 AND w = ?4 AND h = ?5")?
        .execute(params![asset_id, x, y, w, h])?;
    Ok(())
}

/// Record one person's verdict on one face, replacing their earlier one, and
/// end the face's skip.
fn decide(conn: &Connection, asset_id: &str, [x, y, w, h]: [u16; 4], person_id: &str, verdict: Verdict) -> Result<()> {
    unskip(conn, asset_id, [x, y, w, h])?;
    conn.prepare_cached(
        "INSERT INTO face_decision (asset_id, x, y, w, h, person_id, verdict) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (asset_id, x, y, w, h, person_id) DO UPDATE SET verdict = excluded.verdict",
    )?
    .execute(params![asset_id, x, y, w, h, person_id, verdict.as_str()])?;
    Ok(())
}

/// Move every decision of `from` to `into`, then remove `from`, whose id
/// stands for `into` from then on. Where the two decided differently about one
/// face, the assignment wins; where they decided the same, one row is left.
fn merge_person(conn: &Connection, from: &str, into: &str) -> Result<()> {
    // Old ids that stood for `from` now stand for `into`, before deleting
    // `from` would take them with it: an alias never names an alias.
    conn.prepare_cached("UPDATE person_alias SET to_id = ?2 WHERE to_id = ?1")?
        .execute([from, into])?;
    // The survivor keeps its member, and takes the merged person's when it has none.
    conn.prepare_cached(
        "UPDATE person SET member_id = (SELECT member_id FROM person WHERE person_id = ?1)
         WHERE person_id = ?2 AND member_id IS NULL",
    )?
    .execute([from, into])?;
    conn.prepare_cached("INSERT INTO person_alias (from_id, to_id) VALUES (?1, ?2)")?
        .execute([from, into])?;
    // `into` rejected a face `from` assigned: the assignment wins.
    conn.prepare_cached(
        "DELETE FROM face_decision WHERE person_id = ?2 AND verdict = 'reject' AND (asset_id, x, y, w, h) IN
           (SELECT asset_id, x, y, w, h FROM face_decision WHERE person_id = ?1 AND verdict = 'assign')",
    )?
    .execute([from, into])?;
    // `from` rejected a face `into` assigned (the assignment wins) or also rejected.
    conn.prepare_cached(
        "DELETE FROM face_decision WHERE person_id = ?1 AND verdict = 'reject' AND (asset_id, x, y, w, h) IN
           (SELECT asset_id, x, y, w, h FROM face_decision WHERE person_id = ?2)",
    )?
    .execute([from, into])?;
    // No face has a row for both now, and a face `from` assigned was nobody else's.
    conn.prepare_cached("UPDATE face_decision SET person_id = ?2 WHERE person_id = ?1")?
        .execute([from, into])?;
    // What was matched to either is the survivor's.
    conn.prepare_cached("UPDATE face_match SET person_id = ?2 WHERE person_id = ?1")?
        .execute([from, into])?;
    conn.prepare_cached("DELETE FROM person WHERE person_id = ?1")?
        .execute([from])?;
    Ok(())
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
    if let Some(why) = op.malformed() {
        return Ok(Err(why));
    }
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
    // The old id of a merged person stands for the one it was merged into.
    let need_person = |id: &str| -> Result<std::result::Result<String, String>> {
        Ok(existing_person(conn, lib, id)?.ok_or_else(|| format!("no person {id} in this library")))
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
            if !valid_id(album_id) {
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
        Op::AlbumDelete { album_id }
        | Op::AlbumAdd { album_id, .. }
        | Op::AlbumRemove { album_id, .. }
        | Op::AlbumShare { album_id, .. } => need_album(album_id)?,
        Op::AlbumGrant {
            album_id,
            account_id,
            level,
        } => {
            if AccountId::parse(account_id).is_err() {
                Err(format!("{account_id:?} is not an account id"))
            } else if level != READER {
                Err("the only level is reader".into())
            } else {
                need_album(album_id)?
            }
        }
        Op::AlbumRevoke { album_id, account_id } | Op::AlbumLeave { album_id, account_id } => {
            if AccountId::parse(account_id).is_err() {
                Err(format!("{account_id:?} is not an account id"))
            } else {
                need_album(album_id)?
            }
        }
        Op::AlbumGrantGroup {
            album_id,
            group_id,
            level,
        } => {
            if GroupId::parse(group_id).is_err() {
                Err(format!("{group_id:?} is not a group id"))
            } else if level != READER {
                Err("the only level is reader".into())
            } else {
                need_album(album_id)?
            }
        }
        Op::AlbumRevokeGroup { album_id, group_id } => {
            if GroupId::parse(group_id).is_err() {
                Err(format!("{group_id:?} is not a group id"))
            } else {
                need_album(album_id)?
            }
        }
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
        Op::PersonCreate { person_id, .. } => {
            if person_id_taken(conn, person_id)? {
                Err(format!("person {person_id} already exists"))
            } else {
                Ok(())
            }
        }
        Op::PersonRename { person_id, .. }
        | Op::PersonDelete { person_id }
        | Op::PersonLink { person_id, .. }
        | Op::PersonUnlink { person_id }
        | Op::FaceAssign { person_id, .. }
        | Op::FaceReject { person_id, .. }
        | Op::FaceClear { person_id, .. } => need_person(person_id)?.map(drop),
        Op::PersonMerge { person_id, into } => match (need_person(person_id)?, need_person(into)?) {
            (Ok(from), Ok(to)) if from == to => Err("a person cannot be merged into themselves".into()),
            (Ok(_), Ok(_)) => Ok(()),
            (Err(why), _) | (_, Err(why)) => Err(why),
        },
        Op::AlbumCollect { album_id, link_id, .. } => {
            if collect_removed(conn, link_id)? {
                Err(format!("link {link_id} was removed"))
            } else if collect_elsewhere(conn, lib, album_id, link_id)? {
                Err(format!("link {link_id} is another album's"))
            } else {
                need_album(album_id)?
            }
        }
        Op::AlbumCollectRemove { album_id, .. } => need_album(album_id)?,
        Op::AssetDistinct { distinct_id, assets } => {
            if distinct_there(conn, lib, distinct_id)? {
                Err(format!("decision {distinct_id} is already there"))
            } else if distinct_members(conn, lib, assets)?.0.len() < 2 {
                Err("these are one photo".into())
            } else {
                Ok(())
            }
        }
        Op::AssetDistinctClear { distinct_id } => {
            if distinct_there(conn, lib, distinct_id)? {
                Ok(())
            } else {
                Err(format!("no decision {distinct_id} in this library"))
            }
        }
        Op::AssetGuest { .. }
        | Op::AssetRelease { .. }
        | Op::FavoriteSet { .. }
        | Op::AssetTrash { .. }
        | Op::AssetRestore { .. }
        | Op::AssetPurge { .. }
        | Op::FaceIgnore { .. }
        | Op::FaceSkip { .. }
        | Op::FacesEnable { .. }
        | Op::FacesModel { .. } => Ok(()),
    })
}

/// Apply one journal record and advance the library's `applied_seq`.
/// Idempotent: applying the same record twice leaves the same rows.
pub fn apply_record(conn: &Connection, lib: &LibraryId, record: &Record) -> Result<Applied> {
    let mut out = Applied::default();
    match record.parsed_op() {
        Ok(Some(op)) => {
            apply_op(conn, lib, record, &op, &mut out)?;
            if !out.invalid && brought::brings(&record.actor) {
                brought::note(conn, lib, &record.actor, &op)?;
            }
        }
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

/// Whether the decision `distinct_id` to keep photos together is there.
fn distinct_there(conn: &Connection, lib: &LibraryId, distinct_id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM distinct_set WHERE library_id = ?1 AND distinct_id = ?2")?
        .exists(params![lib.as_str(), distinct_id])?)
}

/// The assets named that are there, an old id standing for the one it was merged into, and how
/// many named are not.
fn distinct_members(conn: &Connection, lib: &LibraryId, assets: &[String]) -> Result<(BTreeSet<String>, u32)> {
    let mut members = BTreeSet::new();
    let mut gone = 0;
    for asset in assets {
        match existing_asset(conn, lib, asset)? {
            Some(id) => drop(members.insert(id)),
            None => gone += 1,
        }
    }
    Ok((members, gone))
}

fn forget_distinct(conn: &Connection, lib: &LibraryId, distinct_id: &str) -> Result<()> {
    conn.prepare_cached("DELETE FROM distinct_set WHERE library_id = ?1 AND distinct_id = ?2")?
        .execute(params![lib.as_str(), distinct_id])?;
    Ok(())
}

/// Whether the collect link `link_id` was removed (or its album deleted).
fn collect_removed(conn: &Connection, link_id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM album_collect WHERE link_id = ?1 AND removed = 1")?
        .exists([link_id])?)
}

/// Whether the collect link `link_id` belongs to another album or library.
fn collect_elsewhere(conn: &Connection, lib: &LibraryId, album_id: &str, link_id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM album_collect WHERE link_id = ?1 AND (album_id <> ?2 OR library_id <> ?3)")?
        .exists(params![link_id, album_id, lib.as_str()])?)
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
    // The same for the faces an operation names, without stamping the
    // changes feed: people are not in it yet.
    let each_face = |faces: &[FaceRef], out: &mut Applied, f: &mut dyn FnMut(&str, [u16; 4]) -> Result<()>| -> Result<()> {
        for face in faces {
            match existing_asset(conn, lib, &face.asset)? {
                Some(id) => f(&id, face.face_box.into())?,
                None => out.skipped_refs += 1,
            }
        }
        Ok(())
    };
    // The person a record names; a missing one is a skipped reference.
    let person = |id: &str, out: &mut Applied| -> Result<Option<String>> {
        let found = existing_person(conn, lib, id)?;
        out.skipped_refs += u32::from(found.is_none());
        Ok(found)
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
            if !valid_id(album_id) {
                out.invalid = true;
                return Ok(());
            }
            // First creation wins; an id is never reused across libraries.
            let n = conn
                .prepare_cached(
                    "INSERT OR IGNORE INTO album (album_id, library_id, title, changed_at, changed_by)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )?
                .execute(params![album_id, lib.as_str(), title, record.ts.to_string(), record.actor])?;
            if n > 0 {
                stamp(conn, lib, ChangeKind::Album, album_id)?;
            }
        }
        Op::AlbumRename { album_id, title } => {
            let n = conn
                .prepare_cached(
                    "UPDATE album SET title = ?3, changed_at = ?4, changed_by = ?5 WHERE album_id = ?1 AND library_id = ?2",
                )?
                .execute(params![album_id, lib.as_str(), title, record.ts.to_string(), record.actor])?;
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
            // Its links die with it, and stay dead for an album made later with the same id.
            conn.prepare_cached("UPDATE album_collect SET removed = 1 WHERE album_id = ?1 AND library_id = ?2")?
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
            changed(conn, lib, album_id, record)?;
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
            changed(conn, lib, album_id, record)?;
            each_asset(assets, out, &mut |id| {
                conn.prepare_cached("DELETE FROM album_asset WHERE album_id = ?1 AND asset_id = ?2")?
                    .execute(params![album_id, id])?;
                Ok(())
            })?;
        }
        Op::AlbumShare { album_id, shared } => {
            let n = conn
                .prepare_cached(
                    "UPDATE album SET shared_at = CASE WHEN ?3 = 1 AND shared = 0 THEN ?4 ELSE shared_at END, shared = ?3
                     WHERE album_id = ?1 AND library_id = ?2",
                )?
                .execute(params![album_id, lib.as_str(), *shared as i64, record.ts.to_string()])?;
            out.skipped_refs += u32::from(n == 0);
            if n > 0 {
                changed(conn, lib, album_id, record)?;
                stamp(conn, lib, ChangeKind::Album, album_id)?;
            }
        }
        Op::AlbumGrant {
            album_id,
            account_id,
            level,
        } => {
            if AccountId::parse(account_id).is_err() || level != READER {
                out.invalid = true;
                return Ok(());
            }
            if !album_exists(conn, lib, album_id)? {
                out.skipped_refs += 1;
                return Ok(());
            }
            // Named again after it left: shown again, and from now, so that it is new to it.
            let had_left = conn
                .prepare_cached("DELETE FROM album_left WHERE album_id = ?1 AND account_id = ?2")?
                .execute(params![album_id, account_id])?
                > 0;
            if had_left {
                revoke(conn, album_id, ACCOUNT, account_id)?;
            }
            grant(conn, album_id, ACCOUNT, account_id, level, record)?;
            changed(conn, lib, album_id, record)?;
            stamp(conn, lib, ChangeKind::Album, album_id)?;
        }
        Op::AlbumRevoke { album_id, account_id } => {
            if AccountId::parse(account_id).is_err() {
                out.invalid = true;
                return Ok(());
            }
            if !album_exists(conn, lib, album_id)? {
                out.skipped_refs += 1;
                return Ok(());
            }
            revoke(conn, album_id, ACCOUNT, account_id)?;
            changed(conn, lib, album_id, record)?;
            stamp(conn, lib, ChangeKind::Album, album_id)?;
        }
        Op::AlbumGrantGroup {
            album_id,
            group_id,
            level,
        } => {
            if GroupId::parse(group_id).is_err() || level != READER {
                out.invalid = true;
                return Ok(());
            }
            if !album_exists(conn, lib, album_id)? {
                out.skipped_refs += 1;
                return Ok(());
            }
            grant(conn, album_id, GROUP, group_id, level, record)?;
            changed(conn, lib, album_id, record)?;
            stamp(conn, lib, ChangeKind::Album, album_id)?;
        }
        Op::AlbumRevokeGroup { album_id, group_id } => {
            if GroupId::parse(group_id).is_err() {
                out.invalid = true;
                return Ok(());
            }
            if !album_exists(conn, lib, album_id)? {
                out.skipped_refs += 1;
                return Ok(());
            }
            revoke(conn, album_id, GROUP, group_id)?;
            changed(conn, lib, album_id, record)?;
            stamp(conn, lib, ChangeKind::Album, album_id)?;
        }
        Op::AlbumCollect {
            album_id,
            link_id,
            ends,
            on,
            review,
            guests_see,
        } => {
            // A removed id never comes back, and an id is one album's for good.
            if collect_removed(conn, link_id)? || collect_elsewhere(conn, lib, album_id, link_id)? {
                out.skipped_refs += 1;
                return Ok(());
            }
            if !album_exists(conn, lib, album_id)? {
                out.skipped_refs += 1;
                return Ok(());
            }
            // An album has one link that is not removed: a new one replaces the old.
            conn.prepare_cached(
                "UPDATE album_collect SET removed = 1 WHERE album_id = ?1 AND library_id = ?2 AND link_id <> ?3",
            )?
            .execute(params![album_id, lib.as_str(), link_id])?;
            conn.prepare_cached(
                "INSERT INTO album_collect (link_id, library_id, album_id, ends, on_, review, guests_see, changed_at, changed_by)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT (link_id) DO UPDATE SET ends = excluded.ends, on_ = excluded.on_, review = excluded.review,
                   guests_see = excluded.guests_see, changed_at = excluded.changed_at, changed_by = excluded.changed_by",
            )?
            .execute(params![
                link_id,
                lib.as_str(),
                album_id,
                ends.map(|t| t.to_string()),
                on,
                review,
                guests_see,
                record.ts.to_string(),
                record.actor
            ])?;
            changed(conn, lib, album_id, record)?;
            stamp(conn, lib, ChangeKind::Album, album_id)?;
        }
        Op::AlbumCollectRemove { album_id, link_id } => {
            let n = conn
                .prepare_cached(
                    "UPDATE album_collect SET removed = 1, changed_at = ?4, changed_by = ?5
                     WHERE link_id = ?1 AND album_id = ?2 AND library_id = ?3 AND removed = 0",
                )?
                .execute(params![link_id, album_id, lib.as_str(), record.ts.to_string(), record.actor])?;
            if n == 0 {
                out.skipped_refs += 1;
                return Ok(());
            }
            stamp(conn, lib, ChangeKind::Album, album_id)?;
        }
        Op::AssetGuest {
            asset_id,
            link_id,
            guest_id,
            name,
            waiting,
            ..
        } => each_asset(std::slice::from_ref(asset_id), out, &mut |id| {
            conn.prepare_cached(
                "UPDATE asset SET waiting = ?2, guest_link = ?3, guest_id = ?4, guest_name = ?5 WHERE asset_id = ?1",
            )?
            .execute(params![id, waiting, link_id, guest_id, name])?;
            Ok(())
        })?,
        Op::AssetRelease { asset_id } => each_asset(std::slice::from_ref(asset_id), out, &mut |id| {
            conn.prepare_cached("UPDATE asset SET waiting = 0 WHERE asset_id = ?1")?
                .execute([id])?;
            Ok(())
        })?,
        Op::AlbumLeave { album_id, account_id } => {
            if AccountId::parse(account_id).is_err() {
                out.invalid = true;
                return Ok(());
            }
            if !album_exists(conn, lib, album_id)? {
                out.skipped_refs += 1;
                return Ok(());
            }
            conn.prepare_cached("INSERT OR IGNORE INTO album_left (album_id, account_id) VALUES (?1, ?2)")?
                .execute(params![album_id, account_id])?;
            changed(conn, lib, album_id, record)?;
            stamp(conn, lib, ChangeKind::Album, album_id)?;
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
                conn.prepare_cached(
                    "INSERT INTO purged (library_id, content_hash, times) VALUES (?1, ?2, 1)
                     ON CONFLICT (library_id, content_hash) DO UPDATE SET times = times + 1",
                )?
                .execute(params![lib.as_str(), hash.as_str()])?;
            }
            each_asset(std::slice::from_ref(asset), out, &mut |id| {
                conn.prepare_cached("DELETE FROM asset_alias WHERE asset_id = ?1")?
                    .execute([id])?;
                conn.prepare_cached("DELETE FROM asset_place WHERE asset_id = ?1")?
                    .execute([id])?;
                conn.prepare_cached("DELETE FROM asset_landmark WHERE asset_id = ?1")?
                    .execute([id])?;
                conn.prepare_cached("DELETE FROM face_match WHERE asset_id = ?1")?
                    .execute([id])?;
                // In a rebuild the asset was never there, so a decision it leaves with one photo
                // has to be gone now as it would be then.
                conn.prepare_cached(
                    "DELETE FROM distinct_set WHERE (library_id, distinct_id) IN (
                       SELECT library_id, distinct_id FROM distinct_asset
                       WHERE (library_id, distinct_id) IN (SELECT library_id, distinct_id FROM distinct_asset WHERE asset_id = ?1)
                       GROUP BY library_id, distinct_id HAVING count(*) < 3)",
                )?
                .execute([id])?;
                conn.prepare_cached("DELETE FROM asset WHERE asset_id = ?1")?.execute([id])?;
                Ok(())
            })?;
        }
        Op::PersonCreate { person_id, name } => {
            // First creation wins, in any library, and the old id of a merged
            // person is taken: it stands for the person it was merged into.
            if !person_id_taken(conn, person_id)? {
                conn.prepare_cached(
                    "INSERT INTO person (person_id, library_id, name, changed_at, changed_by) VALUES (?1, ?2, ?3, ?4, ?5)",
                )?
                .execute(params![
                    person_id,
                    lib.as_str(),
                    name.trim(),
                    record.ts.to_string(),
                    record.actor
                ])?;
            }
        }
        Op::PersonRename { person_id, name } => {
            if let Some(p) = person(person_id, out)? {
                conn.prepare_cached("UPDATE person SET name = ?2 WHERE person_id = ?1")?
                    .execute([p.as_str(), name.trim()])?;
                person_changed(conn, &p, record)?;
            }
        }
        Op::PersonMerge { person_id, into } => {
            let (from, to) = (person(person_id, out)?, person(into, out)?);
            if let (Some(from), Some(to)) = (from, to)
                && from != to
            {
                merge_person(conn, &from, &to)?;
                person_changed(conn, &to, record)?;
            }
        }
        Op::PersonLink { person_id, member_id } => {
            if let Some(p) = person(person_id, out)? {
                conn.prepare_cached("UPDATE person SET member_id = ?2 WHERE person_id = ?1")?
                    .execute([p.as_str(), member_id])?;
                person_changed(conn, &p, record)?;
            }
        }
        Op::PersonUnlink { person_id } => {
            if let Some(p) = person(person_id, out)? {
                conn.prepare_cached("UPDATE person SET member_id = NULL WHERE person_id = ?1")?
                    .execute([p.as_str()])?;
                person_changed(conn, &p, record)?;
            }
        }
        Op::PersonDelete { person_id } => {
            // Their decisions and the ids merged into them go with them (cascade).
            if let Some(p) = person(person_id, out)? {
                conn.prepare_cached("DELETE FROM face_match WHERE person_id = ?1")?
                    .execute([&p])?;
                conn.prepare_cached("DELETE FROM person WHERE person_id = ?1")?.execute([p])?;
            }
        }
        Op::FaceAssign { person_id, faces } => {
            if let Some(p) = person(person_id, out)? {
                person_changed(conn, &p, record)?;
                each_face(faces, out, &mut |id, [x, y, w, h]| {
                    // A face is one person's at most: whoever had it has it no more.
                    conn.prepare_cached(
                        "DELETE FROM face_decision
                         WHERE asset_id = ?1 AND x = ?2 AND y = ?3 AND w = ?4 AND h = ?5 AND verdict = 'assign' AND person_id <> ?6",
                    )?
                    .execute(params![id, x, y, w, h, p])?;
                    decide(conn, id, [x, y, w, h], &p, Verdict::Assign)
                })?;
            }
        }
        Op::FaceReject { person_id, faces } => {
            if let Some(p) = person(person_id, out)? {
                person_changed(conn, &p, record)?;
                each_face(faces, out, &mut |id, face| decide(conn, id, face, &p, Verdict::Reject))?;
            }
        }
        Op::FaceClear { person_id, faces } => {
            if let Some(p) = person(person_id, out)? {
                person_changed(conn, &p, record)?;
                each_face(faces, out, &mut |id, [x, y, w, h]| {
                    conn.prepare_cached(
                        "DELETE FROM face_decision WHERE asset_id = ?1 AND x = ?2 AND y = ?3 AND w = ?4 AND h = ?5 AND person_id = ?6",
                    )?
                    .execute(params![id, x, y, w, h, p])?;
                    Ok(())
                })?;
            }
        }
        // Decisions about an ignored face stay; ignoring is not deciding who it is.
        // Ignoring it ends its skip; taking that back does not bring the skip back.
        Op::FaceIgnore { faces, value } => each_face(faces, out, &mut |id, [x, y, w, h]| {
            let sql = if *value {
                unskip(conn, id, [x, y, w, h])?;
                "INSERT OR IGNORE INTO face_ignored (asset_id, x, y, w, h) VALUES (?1, ?2, ?3, ?4, ?5)"
            } else {
                "DELETE FROM face_ignored WHERE asset_id = ?1 AND x = ?2 AND y = ?3 AND w = ?4 AND h = ?5"
            };
            conn.prepare_cached(sql)?.execute(params![id, x, y, w, h])?;
            Ok(())
        })?,
        // A skip leaves every decision about the face as it is.
        Op::FaceSkip { faces, value } => each_face(faces, out, &mut |id, face| {
            if *value {
                let [x, y, w, h] = face;
                conn.prepare_cached("INSERT OR IGNORE INTO face_skipped (asset_id, x, y, w, h) VALUES (?1, ?2, ?3, ?4, ?5)")?
                    .execute(params![id, x, y, w, h])?;
                Ok(())
            } else {
                unskip(conn, id, face)
            }
        })?,
        Op::FacesEnable { value } => {
            conn.prepare_cached("UPDATE library SET faces = ?2 WHERE library_id = ?1")?
                .execute(params![lib.as_str(), *value as i64])?;
        }
        // The assets are not stamped: no answer about one says anything of this.
        Op::AssetDistinct { distinct_id, assets } => {
            forget_distinct(conn, lib, distinct_id)?;
            let (members, gone) = distinct_members(conn, lib, assets)?;
            out.skipped_refs += gone;
            if members.len() >= 2 {
                conn.prepare_cached(
                    "INSERT INTO distinct_set (library_id, distinct_id, seq, at, actor) VALUES (?1, ?2, ?3, ?4, ?5)",
                )?
                .execute(params![
                    lib.as_str(),
                    distinct_id,
                    record.seq as i64,
                    record.ts.to_string(),
                    record.actor
                ])?;
                for id in members {
                    conn.prepare_cached("INSERT INTO distinct_asset (library_id, distinct_id, asset_id) VALUES (?1, ?2, ?3)")?
                        .execute(params![lib.as_str(), distinct_id, id])?;
                }
            }
        }
        Op::AssetDistinctClear { distinct_id } => forget_distinct(conn, lib, distinct_id)?,
        Op::FacesModel { model } => {
            conn.prepare_cached("UPDATE library SET face_model = ?2 WHERE library_id = ?1")?
                .execute(params![lib.as_str(), model])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        FaceDecisions, FaceSettings, Index, Verdict, album_by_id, album_shown, album_shown_to, albums, albums_shown_holding,
        albums_shown_holding_to, asset_shown, asset_shown_to, face_decisions, face_decisions_on, face_settings, persons,
        shown_albums, shown_albums_to, timeline_counts,
    };
    use fotela_protocol::Timestamp;
    use fotela_protocol::journal::FaceBox;

    const EVE: &str = "01JDXP00000000000000000005";
    const GUS: &str = "01JDXP00000000000000000007";

    fn lib() -> LibraryId {
        LibraryId::from_u128(7)
    }

    /// A library with assets P1, P2 (P2 in the trash) and their primary blobs.
    fn fixture() -> Index {
        let ix = Index::create_in_memory().unwrap();
        let c = ix.conn();
        c.execute(
            "INSERT INTO library (library_id, slug, name) VALUES (?1, 'family', 'Family')",
            [lib().as_str()],
        )
        .unwrap();
        for (n, (id, trashed)) in [("P1", None), ("P2", Some("2026-02-01T00:00:00Z"))].into_iter().enumerate() {
            c.execute(
                "INSERT INTO asset (asset_id, library_id, sidecar_key, imported_at, sort_ts, captured_local, trashed_at)
                 VALUES (?1, ?2, ?1 || '.json', '2026-01-01T00:00:00Z', 1000, '2020-01-01T00:00:00', ?3)",
                params![id, lib().as_str(), trashed],
            )
            .unwrap();
            let hash = fotela_protocol::ContentHash::from_bytes(&[n as u8 + 1; 32]);
            c.execute(
                "INSERT INTO blob (library_id, content_hash, asset_id, role, locator, size, mime)
                 VALUES (?1, ?2, ?3, 'primary', 'p:' || ?3, 10, 'image/jpeg')",
                params![lib().as_str(), hash.as_str(), id],
            )
            .unwrap();
        }
        ix
    }

    struct Journal<'a> {
        ix: &'a Index,
        seq: u64,
    }

    impl Journal<'_> {
        fn send(&mut self, actor: &str, op: Op) -> Applied {
            self.seq += 1;
            let record = Record {
                v: 1,
                seq: self.seq,
                ts: Timestamp::from_unix_seconds(1_800_000_000 + self.seq as i64),
                actor: actor.into(),
                op_id: format!("01JDXN{:020}", self.seq),
                op: op.name().into(),
                args: op.args(),
            };
            apply_record(self.ix.conn(), &lib(), &record).unwrap()
        }
        fn raw(&mut self, op: &str, args: Value) -> Applied {
            self.seq += 1;
            let record = Record {
                v: 1,
                seq: self.seq,
                ts: Timestamp::from_unix_seconds(1_800_000_000 + self.seq as i64),
                actor: "cli".into(),
                op_id: format!("01JDXN{:020}", self.seq),
                op: op.into(),
                args,
            };
            apply_record(self.ix.conn(), &lib(), &record).unwrap()
        }
    }

    fn create(j: &mut Journal<'_>, album: &str) {
        j.send(
            "user:a",
            Op::AlbumCreate {
                album_id: album.into(),
                title: format!("Album {album}"),
            },
        );
        j.send(
            "user:a",
            Op::AlbumAdd {
                album_id: album.into(),
                assets: vec!["P1".into(), "P2".into()],
            },
        );
    }

    fn share(j: &mut Journal<'_>, album: &str, on: bool) -> Applied {
        j.send(
            "user:a",
            Op::AlbumShare {
                album_id: album.into(),
                shared: on,
            },
        )
    }

    fn grant(j: &mut Journal<'_>, album: &str, account: &str) -> Applied {
        j.send(
            "user:a",
            Op::AlbumGrant {
                album_id: album.into(),
                account_id: account.into(),
                level: "reader".into(),
            },
        )
    }

    fn revoke(j: &mut Journal<'_>, album: &str, account: &str) -> Applied {
        j.send(
            "user:a",
            Op::AlbumRevoke {
                album_id: album.into(),
                account_id: account.into(),
            },
        )
    }

    #[test]
    fn an_album_is_shown_only_while_its_switch_is_on_and_the_account_is_named() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        create(&mut j, "A");
        grant(&mut j, "A", EVE);
        let c = ix.conn();
        assert!(!album_shown(c, "A", EVE).unwrap(), "named, sharing off");
        share(&mut j, "A", true);
        assert!(album_shown(c, "A", EVE).unwrap());
        assert!(!album_shown(c, "A", GUS).unwrap(), "not named");
        assert!(!album_shown(c, "nope", EVE).unwrap());
        assert_eq!(shown_albums(c, EVE).unwrap().len(), 1);
        assert!(shown_albums(c, GUS).unwrap().is_empty());
    }

    #[test]
    fn switching_sharing_off_keeps_the_people_and_on_again_restores_them() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        create(&mut j, "A");
        share(&mut j, "A", true);
        grant(&mut j, "A", EVE);
        grant(&mut j, "A", GUS);
        share(&mut j, "A", false);
        let c = ix.conn();
        let (_, row) = album_by_id(c, "A").unwrap().unwrap();
        assert!(!row.shared);
        assert_eq!(row.people, [EVE, GUS]);
        assert!(!album_shown(c, "A", EVE).unwrap());
        share(&mut j, "A", true);
        assert!(album_shown(c, "A", EVE).unwrap() && album_shown(c, "A", GUS).unwrap());
    }

    #[test]
    fn granting_twice_and_revoking_someone_not_named_change_nothing() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        create(&mut j, "A");
        assert_eq!(grant(&mut j, "A", EVE), Applied::default());
        assert_eq!(grant(&mut j, "A", EVE), Applied::default());
        assert_eq!(revoke(&mut j, "A", GUS), Applied::default());
        assert_eq!(albums(ix.conn(), &lib()).unwrap()[0].people, [EVE]);
        revoke(&mut j, "A", EVE);
        assert!(albums(ix.conn(), &lib()).unwrap()[0].people.is_empty());
    }

    #[test]
    fn a_deleted_album_leaves_no_grant_even_when_its_id_is_used_again() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        create(&mut j, "A");
        share(&mut j, "A", true);
        grant(&mut j, "A", EVE);
        j.send("user:a", Op::AlbumDelete { album_id: "A".into() });
        let c = ix.conn();
        let left: i64 = c.query_row("SELECT count(*) FROM album_grant", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
        create(&mut j, "A");
        let (_, row) = album_by_id(c, "A").unwrap().unwrap();
        assert!(!row.shared && row.people.is_empty());
        assert!(!asset_shown(c, "P1", EVE).unwrap());
    }

    #[test]
    fn an_asset_is_shown_only_when_it_is_out_of_the_trash_and_in_a_shown_album() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        create(&mut j, "A");
        create(&mut j, "B");
        share(&mut j, "A", true);
        grant(&mut j, "A", EVE);
        grant(&mut j, "B", EVE); // B is not shared
        let c = ix.conn();
        assert!(asset_shown(c, "P1", EVE).unwrap());
        assert_eq!(albums_shown_holding(c, "P1", EVE).unwrap(), ["A"]);
        assert!(!asset_shown(c, "P2", EVE).unwrap(), "in the trash");
        assert!(!asset_shown(c, "P1", GUS).unwrap());
        assert!(!asset_shown(c, "nope", EVE).unwrap());
        j.send(
            "user:a",
            Op::AlbumRemove {
                album_id: "A".into(),
                assets: vec!["P1".into()],
            },
        );
        assert!(!asset_shown(c, "P1", EVE).unwrap());
    }

    #[test]
    fn the_old_id_of_a_merged_asset_is_shown_as_the_asset_it_was_merged_into() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        create(&mut j, "A");
        share(&mut j, "A", true);
        grant(&mut j, "A", EVE);
        ix.conn()
            .execute(
                "INSERT INTO asset_alias (alias_id, library_id, asset_id, sidecar_key) VALUES ('OLD', ?1, 'P1', 'old.json')",
                [lib().as_str()],
            )
            .unwrap();
        assert!(asset_shown(ix.conn(), "OLD", EVE).unwrap());
    }

    #[test]
    fn a_grant_of_another_level_or_to_no_account_id_is_skipped_on_replay_and_refused_live() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        create(&mut j, "A");
        let other = j.raw("album.grant", json!({"album_id": "A", "account_id": EVE, "level": "writer"}));
        assert!(other.invalid);
        let bad = j.raw(
            "album.grant",
            json!({"album_id": "A", "account_id": "eve", "level": "reader"}),
        );
        assert!(bad.invalid);
        assert!(j.raw("album.revoke", json!({"album_id": "A", "account_id": "eve"})).invalid);
        assert!(albums(ix.conn(), &lib()).unwrap()[0].people.is_empty());

        let c = ix.conn();
        let live = |op: Op| validate_op(c, &lib(), &op).unwrap();
        assert!(
            live(Op::AlbumGrant {
                album_id: "A".into(),
                account_id: EVE.into(),
                level: "writer".into()
            })
            .is_err()
        );
        assert!(
            live(Op::AlbumGrant {
                album_id: "A".into(),
                account_id: "eve".into(),
                level: "reader".into()
            })
            .is_err()
        );
        assert!(
            live(Op::AlbumShare {
                album_id: "nope".into(),
                shared: true
            })
            .is_err()
        );
        assert!(
            live(Op::AlbumGrant {
                album_id: "A".into(),
                account_id: EVE.into(),
                level: "reader".into()
            })
            .is_ok()
        );
    }

    const KIN: &str = "01JDXQ00000000000000000003";
    const PALS: &str = "01JDXQ00000000000000000004";

    fn grant_group(j: &mut Journal<'_>, album: &str, group: &str) -> Applied {
        j.send(
            "user:a",
            Op::AlbumGrantGroup {
                album_id: album.into(),
                group_id: group.into(),
                level: "reader".into(),
            },
        )
    }

    fn leave(j: &mut Journal<'_>, album: &str, account: &str) -> Applied {
        j.send(
            &format!("user:{account}"),
            Op::AlbumLeave {
                album_id: album.into(),
                account_id: account.into(),
            },
        )
    }

    fn kin() -> Vec<String> {
        vec![KIN.to_string()]
    }

    #[test]
    fn an_album_shown_to_a_group_is_shown_to_an_account_in_it_and_to_no_one_else() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        create(&mut j, "A");
        share(&mut j, "A", true);
        grant_group(&mut j, "A", KIN);
        let c = ix.conn();
        assert!(album_shown_to(c, "A", EVE, &kin()).unwrap());
        assert!(!album_shown_to(c, "A", EVE, &[PALS.to_string()]).unwrap());
        assert!(
            !album_shown(c, "A", EVE).unwrap(),
            "without its groups the account is not named"
        );
        assert!(asset_shown_to(c, "P1", GUS, &kin()).unwrap());
        assert_eq!(shown_albums_to(c, EVE, &kin()).unwrap().len(), 1);
        let (_, row) = album_by_id(c, "A").unwrap().unwrap();
        assert_eq!(row.groups, [KIN]);
        assert!(row.people.is_empty());
        j.send(
            "user:a",
            Op::AlbumRevokeGroup {
                album_id: "A".into(),
                group_id: KIN.into(),
            },
        );
        assert!(!album_shown_to(c, "A", EVE, &kin()).unwrap());
    }

    #[test]
    fn an_account_that_left_an_album_is_not_shown_it_until_a_grant_names_it_again() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        create(&mut j, "A");
        share(&mut j, "A", true);
        grant(&mut j, "A", EVE);
        grant_group(&mut j, "A", KIN);
        assert_eq!(leave(&mut j, "A", EVE), Applied::default());
        let c = ix.conn();
        assert!(
            !album_shown_to(c, "A", EVE, &kin()).unwrap(),
            "neither by name nor by its group"
        );
        assert!(albums_shown_holding_to(c, "P1", EVE, &kin()).unwrap().is_empty());
        assert!(
            album_shown_to(c, "A", GUS, &kin()).unwrap(),
            "the group's other members still see it"
        );
        grant(&mut j, "A", EVE);
        assert!(album_shown_to(c, "A", EVE, &[]).unwrap());
        let since = shown_albums_to(c, EVE, &[]).unwrap()[0].2.clone();
        assert_eq!(
            since,
            Some(Timestamp::from_unix_seconds(1_800_000_000 + j.seq as i64).to_string()),
            "invited back, it is new from the grant that named it again"
        );
    }

    #[test]
    fn a_deleted_album_leaves_no_group_grant_or_left_mark_even_when_its_id_is_used_again() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        create(&mut j, "A");
        share(&mut j, "A", true);
        grant_group(&mut j, "A", KIN);
        leave(&mut j, "A", EVE);
        j.send("user:a", Op::AlbumDelete { album_id: "A".into() });
        create(&mut j, "A");
        share(&mut j, "A", true);
        let c = ix.conn();
        for table in ["album_grant", "album_left"] {
            let n: i64 = c
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0, "{table}");
        }
        assert!(!album_shown_to(c, "A", GUS, &kin()).unwrap());
    }

    #[test]
    fn an_album_became_shown_when_the_later_of_its_sharing_and_its_first_grant_came() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        create(&mut j, "A"); // seq 1, 2
        grant(&mut j, "A", EVE); // seq 3
        share(&mut j, "A", true); // seq 4
        grant_group(&mut j, "A", KIN); // seq 5
        grant(&mut j, "A", EVE); // seq 6: given again, keeps seq 3
        let at = |seq: i64| Some(Timestamp::from_unix_seconds(1_800_000_000 + seq).to_string());
        let c = ix.conn();
        let since = |groups: &[String]| shown_albums_to(c, EVE, groups).unwrap()[0].2.clone();
        assert_eq!(since(&[]), at(4), "shared after the grant");
        assert_eq!(since(&kin()), at(4), "the earliest grant that shows it");
        share(&mut j, "A", false); // seq 7
        share(&mut j, "A", true); // seq 8
        share(&mut j, "A", true); // seq 9: already on
        assert_eq!(since(&[]), at(8));
        assert_eq!(shown_albums_to(c, GUS, &kin()).unwrap()[0].2, at(8));
    }

    #[test]
    fn a_group_grant_of_another_level_or_to_no_group_id_and_a_leave_of_no_account_id_are_skipped_and_refused_live() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        create(&mut j, "A");
        assert!(
            j.raw(
                "album.grant_group",
                json!({"album_id": "A", "group_id": KIN, "level": "writer"})
            )
            .invalid
        );
        assert!(
            j.raw(
                "album.grant_group",
                json!({"album_id": "A", "group_id": "kin", "level": "reader"})
            )
            .invalid
        );
        assert!(
            j.raw("album.revoke_group", json!({"album_id": "A", "group_id": "kin"}))
                .invalid
        );
        assert!(j.raw("album.leave", json!({"album_id": "A", "account_id": "eve"})).invalid);
        assert_eq!(grant_group(&mut j, "gone", KIN).skipped_refs, 1);
        assert_eq!(leave(&mut j, "gone", EVE).skipped_refs, 1);
        let c = ix.conn();
        let live = |op: Op| validate_op(c, &lib(), &op).unwrap();
        assert!(
            live(Op::AlbumGrantGroup {
                album_id: "A".into(),
                group_id: "kin".into(),
                level: "reader".into()
            })
            .is_err()
        );
        assert!(
            live(Op::AlbumLeave {
                album_id: "nope".into(),
                account_id: EVE.into()
            })
            .is_err()
        );
        assert!(
            live(Op::AlbumGrantGroup {
                album_id: "A".into(),
                group_id: KIN.into(),
                level: "reader".into()
            })
            .is_ok()
        );
    }

    #[test]
    fn sharing_an_album_that_does_not_exist_is_a_skipped_reference() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        assert_eq!(share(&mut j, "gone", true).skipped_refs, 1);
        assert_eq!(grant(&mut j, "gone", EVE).skipped_refs, 1);
        assert_eq!(revoke(&mut j, "gone", EVE).skipped_refs, 1);
    }

    #[test]
    fn an_album_names_who_changed_it_last_and_when() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        create(&mut j, "A");
        let row = |ix: &Index| albums(ix.conn(), &lib()).unwrap().remove(0);
        assert_eq!(row(&ix).changed_by.as_deref(), Some("user:a"));
        j.send(
            "user:b",
            Op::AlbumRename {
                album_id: "A".into(),
                title: "Renamed".into(),
            },
        );
        let renamed = row(&ix);
        assert_eq!(renamed.changed_by.as_deref(), Some("user:b"));
        assert_eq!(
            renamed.changed_at,
            Some(Timestamp::from_unix_seconds(1_800_000_000 + j.seq as i64).to_string())
        );
        j.send(
            "user:c",
            Op::AlbumShare {
                album_id: "A".into(),
                shared: true,
            },
        );
        assert_eq!(row(&ix).changed_by.as_deref(), Some("user:c"));
        j.send(
            "user:d",
            Op::AlbumRemove {
                album_id: "A".into(),
                assets: vec!["P1".into()],
            },
        );
        assert_eq!(row(&ix).changed_by.as_deref(), Some("user:d"));
    }

    // ---- people and faces ------------------------------------------------

    /// The index's tables without what every record changes: the library's
    /// `applied_seq` and the idempotency keys.
    fn state(ix: &Index) -> Vec<String> {
        let dump = crate::dump(ix.conn()).unwrap();
        let tables = dump.split("# applied_op").next().unwrap();
        tables.lines().skip(2).map(str::to_owned).collect()
    }

    /// Face `n` of an asset: the n-th tenth of the picture's width, at the top.
    fn face(asset: &str, n: u16) -> FaceRef {
        FaceRef {
            asset: asset.into(),
            face_box: FaceBox::new(n * 1000, 0, 1000, 1000).unwrap(),
        }
    }

    /// `(asset, face number, person, verdict)` of every decision of the library.
    fn decided(ix: &Index) -> Vec<(String, u16, String, Verdict)> {
        face_decisions(ix.conn(), &lib())
            .unwrap()
            .decisions
            .into_iter()
            .map(|d| (d.face.asset, number(d.face.face_box), d.person_id, d.verdict))
            .collect()
    }

    fn number(face_box: FaceBox) -> u16 {
        <[u16; 4]>::from(face_box)[0] / 1000
    }

    fn ignored(ix: &Index) -> Vec<(String, u16)> {
        face_decisions(ix.conn(), &lib())
            .unwrap()
            .ignored
            .into_iter()
            .map(|f| (f.asset, number(f.face_box)))
            .collect()
    }

    fn skipped(ix: &Index) -> Vec<(String, u16)> {
        face_decisions(ix.conn(), &lib())
            .unwrap()
            .skipped
            .into_iter()
            .map(|f| (f.asset, number(f.face_box)))
            .collect()
    }

    fn d(asset: &str, n: u16, person: &str, verdict: Verdict) -> (String, u16, String, Verdict) {
        (asset.into(), n, person.into(), verdict)
    }

    fn names(ix: &Index) -> Vec<(String, String, u64)> {
        persons(ix.conn(), &lib())
            .unwrap()
            .into_iter()
            .map(|p| (p.person_id, p.name, p.faces))
            .collect()
    }

    impl Journal<'_> {
        fn person(&mut self, id: &str, name: &str) -> Applied {
            self.send(
                "user:a",
                Op::PersonCreate {
                    person_id: id.into(),
                    name: name.into(),
                },
            )
        }
        fn assign(&mut self, person: &str, faces: Vec<FaceRef>) -> Applied {
            self.send(
                "user:a",
                Op::FaceAssign {
                    person_id: person.into(),
                    faces,
                },
            )
        }
        fn reject(&mut self, person: &str, faces: Vec<FaceRef>) -> Applied {
            self.send(
                "user:a",
                Op::FaceReject {
                    person_id: person.into(),
                    faces,
                },
            )
        }
        fn clear(&mut self, person: &str, faces: Vec<FaceRef>) -> Applied {
            self.send(
                "user:a",
                Op::FaceClear {
                    person_id: person.into(),
                    faces,
                },
            )
        }
        fn merge(&mut self, person: &str, into: &str) -> Applied {
            self.send(
                "user:a",
                Op::PersonMerge {
                    person_id: person.into(),
                    into: into.into(),
                },
            )
        }
        fn delete(&mut self, person: &str) -> Applied {
            self.send(
                "user:a",
                Op::PersonDelete {
                    person_id: person.into(),
                },
            )
        }
    }

    use Verdict::{Assign, Reject};

    #[test]
    fn a_person_created_twice_keeps_the_first_name_and_names_are_kept_trimmed() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        assert_eq!(j.person("anna", "  Anna \t"), Applied::default());
        assert_eq!(j.person("anna", "Someone else"), Applied::default());
        assert_eq!(names(&ix), [("anna".into(), "Anna".into(), 0)]);
        j.send(
            "user:a",
            Op::PersonRename {
                person_id: "anna".into(),
                name: " Anna B ".into(),
            },
        );
        assert_eq!(names(&ix), [("anna".into(), "Anna B".into(), 0)]);
    }

    #[test]
    fn naming_a_person_who_does_not_exist_is_a_skipped_reference_and_changes_nothing() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        let before = state(&ix);
        let rename = Op::PersonRename {
            person_id: "ghost".into(),
            name: "Ghost".into(),
        };
        assert_eq!(j.send("user:a", rename).skipped_refs, 1);
        assert_eq!(j.delete("ghost").skipped_refs, 1);
        assert_eq!(j.merge("ghost", "anna").skipped_refs, 1);
        assert_eq!(j.merge("anna", "ghost").skipped_refs, 1);
        assert_eq!(j.merge("ghost", "nobody").skipped_refs, 2);
        assert_eq!(j.assign("ghost", vec![face("P1", 1)]).skipped_refs, 1);
        assert_eq!(j.reject("ghost", vec![face("P1", 1)]).skipped_refs, 1);
        assert_eq!(j.clear("ghost", vec![face("P1", 1)]).skipped_refs, 1);
        assert_eq!(state(&ix), before);
    }

    #[test]
    fn assigning_a_face_takes_it_from_whoever_had_it_and_replaces_the_persons_own_rejection() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        j.person("bob", "Bob");
        j.reject("anna", vec![face("P1", 1)]);
        j.assign("bob", vec![face("P1", 1)]);
        assert_eq!(decided(&ix), [d("P1", 1, "anna", Reject), d("P1", 1, "bob", Assign)]);
        assert_eq!(j.assign("anna", vec![face("P1", 1)]), Applied::default());
        assert_eq!(decided(&ix), [d("P1", 1, "anna", Assign)]);
    }

    #[test]
    fn rejecting_a_face_takes_back_its_assignment_to_that_person_and_to_no_other() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        j.person("bob", "Bob");
        j.assign("anna", vec![face("P1", 1)]);
        j.reject("bob", vec![face("P1", 1)]);
        assert_eq!(decided(&ix), [d("P1", 1, "anna", Assign), d("P1", 1, "bob", Reject)]);
        j.reject("anna", vec![face("P1", 1)]);
        assert_eq!(decided(&ix), [d("P1", 1, "anna", Reject), d("P1", 1, "bob", Reject)]);
    }

    #[test]
    fn clearing_takes_back_one_persons_decision_about_a_face_and_leaves_the_rest() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        j.person("bob", "Bob");
        j.assign("anna", vec![face("P1", 1)]);
        j.reject("bob", vec![face("P1", 1)]);
        j.reject("anna", vec![face("P1", 2)]);
        assert_eq!(j.clear("anna", vec![face("P1", 1), face("P1", 3)]), Applied::default());
        assert_eq!(decided(&ix), [d("P1", 1, "bob", Reject), d("P1", 2, "anna", Reject)]);
        j.clear("bob", vec![face("P1", 1)]);
        assert_eq!(decided(&ix), [d("P1", 2, "anna", Reject)]);
    }

    #[test]
    fn ignoring_a_face_keeps_the_decisions_about_it_and_false_takes_it_back() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        j.assign("anna", vec![face("P1", 1)]);
        let ignore = |j: &mut Journal<'_>, faces: Vec<FaceRef>, value: bool| j.send("user:a", Op::FaceIgnore { faces, value });
        ignore(&mut j, vec![face("P1", 1), face("P2", 2)], true);
        ignore(&mut j, vec![face("P1", 1)], true);
        assert_eq!(ignored(&ix), [("P1".into(), 1), ("P2".into(), 2)]);
        assert_eq!(decided(&ix), [d("P1", 1, "anna", Assign)]);
        ignore(&mut j, vec![face("P1", 1)], false);
        assert_eq!(ignored(&ix), [("P2".into(), 2)]);
        assert_eq!(decided(&ix), [d("P1", 1, "anna", Assign)]);
    }

    #[test]
    fn skipping_a_face_keeps_the_decisions_about_it_false_takes_it_back_and_a_later_decision_ends_it() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        j.reject("anna", vec![face("P1", 1)]);
        let skip = |j: &mut Journal<'_>, faces: Vec<FaceRef>, value: bool| j.send("user:a", Op::FaceSkip { faces, value });
        let ignore = |j: &mut Journal<'_>, faces: Vec<FaceRef>, value: bool| j.send("user:a", Op::FaceIgnore { faces, value });
        let all = |n: u16| (1..=n).map(|i| face("P1", i)).collect::<Vec<_>>();
        assert_eq!(skip(&mut j, all(5), true), Applied::default());
        skip(&mut j, vec![face("P1", 1)], true);
        let p1 = |ns: &[u16]| ns.iter().map(|&n| ("P1".to_owned(), n)).collect::<Vec<_>>();
        assert_eq!(skipped(&ix), p1(&[1, 2, 3, 4, 5]));
        assert_eq!(decided(&ix), [d("P1", 1, "anna", Reject)]);
        skip(&mut j, vec![face("P1", 5)], false);
        assert_eq!(skipped(&ix), p1(&[1, 2, 3, 4]));
        // An assignment, a rejection or ignoring the face ends its skip; clearing a decision,
        // taking an ignoring back or naming a person who does not exist does not.
        j.assign("anna", vec![face("P1", 1)]);
        j.reject("anna", vec![face("P1", 2)]);
        ignore(&mut j, vec![face("P1", 3)], true);
        assert_eq!(skipped(&ix), p1(&[4]));
        skip(&mut j, vec![face("P1", 1), face("P1", 3)], true);
        j.clear("anna", vec![face("P1", 1)]);
        ignore(&mut j, vec![face("P1", 3)], false);
        assert_eq!(j.assign("ghost", vec![face("P1", 4)]).skipped_refs, 1);
        assert_eq!(skipped(&ix), p1(&[1, 3, 4]));
        // A purged asset takes its skipped faces with it.
        j.send(
            "cli",
            Op::AssetPurge {
                asset: "P1".into(),
                content_hashes: Vec::new(),
            },
        );
        assert!(skipped(&ix).is_empty());
        assert_eq!(skip(&mut j, vec![face("P1", 1)], true).skipped_refs, 1);
    }

    #[test]
    fn a_merged_persons_decisions_move_to_the_survivor_whom_the_old_id_names_from_then_on() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        j.person("bob", "Bob");
        j.assign("bob", vec![face("P1", 1)]);
        j.reject("bob", vec![face("P1", 2)]);
        assert_eq!(j.merge("bob", "anna"), Applied::default());
        assert_eq!(names(&ix), [("anna".into(), "Anna".into(), 1)]);
        assert_eq!(decided(&ix), [d("P1", 1, "anna", Assign), d("P1", 2, "anna", Reject)]);
        // Later records naming bob are about anna.
        assert_eq!(j.assign("bob", vec![face("P1", 3)]), Applied::default());
        j.send(
            "user:b",
            Op::PersonRename {
                person_id: "bob".into(),
                name: "Annie".into(),
            },
        );
        assert_eq!(names(&ix), [("anna".into(), "Annie".into(), 2)]);
    }

    #[test]
    fn a_collect_link_is_made_changed_removed_for_good_and_dies_with_its_album() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        const L1: &str = "01JDXT00000000000000000001";
        const L2: &str = "01JDXT00000000000000000002";
        let collect = |link: &str, on: bool| Op::AlbumCollect {
            album_id: "A".into(),
            link_id: link.into(),
            ends: None,
            on,
            review: true,
            guests_see: false,
        };
        let c = ix.conn();
        assert_eq!(j.send("user:a", collect(L1, true)).skipped_refs, 1, "no album yet");
        create(&mut j, "A");
        assert_eq!(j.send("user:a", collect(L1, true)), Applied::default());
        assert!(crate::album_collect_link(c, "A").unwrap().unwrap().on);
        j.send("user:a", collect(L1, false));
        let row = crate::collect_link(c, L1).unwrap().unwrap();
        assert!(!row.on && !row.removed);
        // A second link replaces the first; the first never comes back.
        j.send("user:a", collect(L2, true));
        assert!(crate::collect_link(c, L1).unwrap().unwrap().removed);
        assert_eq!(j.send("user:a", collect(L1, true)).skipped_refs, 1);
        assert_eq!(crate::album_collect_link(c, "A").unwrap().unwrap().link_id, L2);
        j.send(
            "user:a",
            Op::AlbumCollectRemove {
                album_id: "A".into(),
                link_id: L2.into(),
            },
        );
        assert_eq!(crate::album_collect_link(c, "A").unwrap(), None);
        // A link of a deleted album stays dead for an album made later with the same id.
        const L3: &str = "01JDXT00000000000000000003";
        j.send("user:a", collect(L3, true));
        j.send("user:a", Op::AlbumDelete { album_id: "A".into() });
        create(&mut j, "A");
        assert_eq!(j.send("user:a", collect(L3, true)).skipped_refs, 1);
        assert_eq!(crate::album_collect_link(c, "A").unwrap(), None);
    }

    #[test]
    fn a_waiting_file_is_in_no_read_but_the_waiting_list_until_let_in_and_waits_again_after_the_trash() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        const L1: &str = "01JDXT00000000000000000001";
        let c = ix.conn();
        create(&mut j, "A");
        j.send(
            "user:a",
            Op::AlbumCollect {
                album_id: "A".into(),
                link_id: L1.into(),
                ends: None,
                on: true,
                review: true,
                guests_see: false,
            },
        );
        let guest = "0123456789abcdef0123456789abcdef";
        assert_eq!(timeline_counts(c, &lib()).unwrap().0, 1);
        j.send(
            "link:01JDXT00000000000000000001",
            Op::AssetGuest {
                asset_id: "P1".into(),
                album_id: "A".into(),
                link_id: L1.into(),
                guest_id: guest.into(),
                name: "Rose".into(),
                waiting: true,
            },
        );
        assert_eq!(timeline_counts(c, &lib()).unwrap().0, 0, "waiting is left out");
        assert!(crate::asset_waiting(c, "P1").unwrap());
        let waiting = crate::waiting_in_album(c, &lib(), "A").unwrap();
        assert_eq!(waiting.len(), 1);
        assert_eq!((waiting[0].asset_id.as_str(), waiting[0].guest_name.as_str()), ("P1", "Rose"));
        assert_eq!(crate::guest_assets(c, L1, guest).unwrap().len(), 1);
        assert_eq!(crate::guest_assets(c, L1, &"f".repeat(32)).unwrap().len(), 0);
        assert_eq!(crate::collect_usage(c, L1).unwrap(), (1, 10));
        // Left out, then restored: waiting again.
        j.send(
            "user:a",
            Op::AssetTrash {
                assets: vec!["P1".into()],
            },
        );
        assert!(crate::waiting_in_album(c, &lib(), "A").unwrap().is_empty());
        j.send(
            "user:a",
            Op::AssetRestore {
                assets: vec!["P1".into()],
            },
        );
        assert_eq!(crate::waiting_in_album(c, &lib(), "A").unwrap().len(), 1);
        assert_eq!(timeline_counts(c, &lib()).unwrap().0, 0);
        j.send("user:a", Op::AssetRelease { asset_id: "P1".into() });
        assert_eq!(timeline_counts(c, &lib()).unwrap().0, 1, "let in");
        assert!(crate::waiting_in_album(c, &lib(), "A").unwrap().is_empty());
        // A guest's file of an asset that is gone is a skipped reference.
        let gone = j.send(
            "link:01JDXT00000000000000000001",
            Op::AssetRelease { asset_id: "NOPE".into() },
        );
        assert_eq!(gone.skipped_refs, 1);
    }

    #[test]
    fn a_persons_member_is_linked_unlinked_kept_by_a_merge_and_gone_with_the_person() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        let member = |ix: &Index, p: &str| -> Option<String> {
            ix.conn()
                .query_row("SELECT member_id FROM person WHERE person_id = ?1", [p], |r| r.get(0))
                .unwrap()
        };
        let link = |p: &str, m: &str| Op::PersonLink {
            person_id: p.into(),
            member_id: m.into(),
        };
        const HUA: &str = "01JDXS00000000000000000001";
        const WEI: &str = "01JDXS00000000000000000002";
        j.person("anna", "Anna");
        j.person("bob", "Bob");
        j.person("cy", "Cy");
        assert_eq!(j.send("user:a", link("anna", HUA)), Applied::default());
        assert_eq!(member(&ix, "anna").as_deref(), Some(HUA));
        // Through an old id, as every person operation.
        j.send("user:a", link("bob", WEI));
        j.merge("bob", "anna");
        assert_eq!(member(&ix, "anna").as_deref(), Some(HUA), "the survivor keeps its own");
        j.merge("cy", "anna");
        j.send("user:a", Op::PersonUnlink { person_id: "cy".into() });
        assert_eq!(member(&ix, "anna"), None);
        j.person("dan", "Dan");
        j.send("user:a", link("dan", WEI));
        j.merge("dan", "anna");
        assert_eq!(
            member(&ix, "anna").as_deref(),
            Some(WEI),
            "the survivor without one takes the merged one's"
        );
        j.send(
            "user:a",
            Op::PersonDelete {
                person_id: "anna".into(),
            },
        );
        assert_eq!(
            crate::persons_of_member(ix.conn(), WEI).unwrap(),
            Vec::<(String, String)>::new()
        );
        // A person that does not exist is a skipped reference; a member id that is no ULID is malformed.
        assert_eq!(j.send("user:a", link("nobody", HUA)).skipped_refs, 1);
        j.person("eve", "Eve");
        assert!(j.send("user:a", link("eve", "not-a-member")).invalid);
        assert_eq!(member(&ix, "eve"), None);
    }

    #[test]
    fn when_a_merge_meets_an_assignment_and_a_rejection_of_one_face_the_assignment_wins() {
        for (from, into) in [("bob", "anna"), ("anna", "bob")] {
            let ix = fixture();
            let mut j = Journal { ix: &ix, seq: 0 };
            j.person("anna", "Anna");
            j.person("bob", "Bob");
            j.assign("anna", vec![face("P1", 1)]);
            j.reject("bob", vec![face("P1", 1)]);
            j.reject("anna", vec![face("P1", 2)]);
            j.assign("bob", vec![face("P1", 2)]);
            j.reject("anna", vec![face("P1", 3)]);
            j.reject("bob", vec![face("P1", 3)]);
            j.merge(from, into);
            assert_eq!(
                decided(&ix),
                [d("P1", 1, into, Assign), d("P1", 2, into, Assign), d("P1", 3, into, Reject)],
                "{from} into {into}"
            );
        }
    }

    #[test]
    fn merges_follow_a_chain_to_its_last_person_and_merging_into_oneself_changes_nothing() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        for id in ["anna", "bob", "cleo"] {
            j.person(id, id);
        }
        j.merge("anna", "bob");
        j.merge("bob", "cleo");
        assert_eq!(j.assign("anna", vec![face("P1", 1)]), Applied::default());
        assert_eq!(decided(&ix), [d("P1", 1, "cleo", Assign)]);
        let before = state(&ix);
        assert_eq!(j.merge("cleo", "anna"), Applied::default());
        assert_eq!(j.merge("anna", "bob"), Applied::default());
        assert_eq!(j.person("anna", "Anna again"), Applied::default(), "the id is taken");
        assert_eq!(state(&ix), before);
        assert_eq!(names(&ix), [("cleo".into(), "cleo".into(), 1)]);
    }

    #[test]
    fn deleting_a_person_removes_their_decisions_and_frees_the_ids_merged_into_them() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        j.person("bob", "Bob");
        j.assign("bob", vec![face("P1", 1)]);
        j.merge("bob", "anna");
        j.reject("anna", vec![face("P1", 2)]);
        // bob stands for anna: this deletes anna.
        assert_eq!(j.delete("bob"), Applied::default());
        assert!(names(&ix).is_empty());
        assert!(decided(&ix).is_empty());
        assert_eq!(j.assign("bob", vec![face("P1", 1)]).skipped_refs, 1);
        j.person("bob", "Another Bob");
        j.person("anna", "Another Anna");
        assert_eq!(
            names(&ix),
            [
                ("anna".into(), "Another Anna".into(), 0),
                ("bob".into(), "Another Bob".into(), 0)
            ]
        );
        assert!(decided(&ix).is_empty());
    }

    #[test]
    fn a_purged_asset_takes_its_faces_with_it() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        j.assign("anna", vec![face("P1", 1), face("P2", 1)]);
        j.send(
            "user:a",
            Op::FaceIgnore {
                faces: vec![face("P1", 2)],
                value: true,
            },
        );
        j.send(
            "cli",
            Op::AssetPurge {
                asset: "P1".into(),
                content_hashes: Vec::new(),
            },
        );
        assert_eq!(decided(&ix), [d("P2", 1, "anna", Assign)]);
        assert!(ignored(&ix).is_empty());
        assert_eq!(j.assign("anna", vec![face("P1", 1), face("P2", 2)]).skipped_refs, 1);
        assert_eq!(decided(&ix), [d("P2", 1, "anna", Assign), d("P2", 2, "anna", Assign)]);
    }

    #[test]
    fn a_face_named_by_a_merged_assets_old_id_lands_on_the_asset_it_was_merged_into() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        ix.conn()
            .execute(
                "INSERT INTO asset_alias (alias_id, library_id, asset_id, sidecar_key) VALUES ('OLD', ?1, 'P1', 'old.json')",
                [lib().as_str()],
            )
            .unwrap();
        j.person("anna", "Anna");
        assert_eq!(j.assign("anna", vec![face("OLD", 1)]), Applied::default());
        assert_eq!(decided(&ix), [d("P1", 1, "anna", Assign)]);
        let on = face_decisions_on(ix.conn(), &lib(), &["OLD".into()]).unwrap();
        assert_eq!(on.decisions.len(), 1);
        assert_eq!(on.decisions[0].face.asset, "P1");
    }

    #[test]
    fn the_face_switch_is_what_the_last_record_said() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        let on = |ix: &Index| face_settings(ix.conn(), &lib()).unwrap().enabled;
        assert!(!on(&ix), "off until switched on");
        for value in [true, true, false, true] {
            j.send("user:admin", Op::FacesEnable { value });
            assert_eq!(on(&ix), value);
        }
        assert_eq!(
            face_settings(ix.conn(), &LibraryId::from_u128(8)).unwrap(),
            FaceSettings::default(),
            "no such library"
        );
    }

    #[test]
    fn the_face_model_is_the_one_the_last_record_named_as_written_and_none_before_any() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        let model = |ix: &Index| face_settings(ix.conn(), &lib()).unwrap().model;
        assert_eq!(model(&ix), None, "the default until a record names one");
        // A model this build does not know is kept: a later build may know it.
        for name in ["edgeface", "sface", "arcface-r100", "edgeface"] {
            j.send("user:admin", Op::FacesModel { model: name.into() });
            assert_eq!(model(&ix).as_deref(), Some(name));
        }
        j.send("user:admin", Op::FacesEnable { value: true });
        assert_eq!(
            face_settings(ix.conn(), &lib()).unwrap(),
            FaceSettings {
                enabled: true,
                model: Some("edgeface".into())
            },
            "the switch and the model are kept apart"
        );
        assert!(j.raw("faces.model", json!({"model": "SFace"})).invalid);
        assert_eq!(model(&ix).as_deref(), Some("edgeface"), "a malformed record changes nothing");
    }

    #[test]
    fn people_and_faces_records_stamp_nothing_in_the_changes_feed() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        let head = crate::feed_head(ix.conn(), &lib()).unwrap();
        j.person("anna", "Anna");
        j.person("bob", "Bob");
        j.assign("anna", vec![face("P1", 1)]);
        j.reject("bob", vec![face("P1", 1)]);
        j.clear("bob", vec![face("P1", 1)]);
        j.send(
            "user:a",
            Op::FaceIgnore {
                faces: vec![face("P2", 1)],
                value: true,
            },
        );
        j.merge("bob", "anna");
        j.delete("anna");
        j.send("user:a", Op::FacesEnable { value: true });
        j.send(
            "user:a",
            Op::FacesModel {
                model: "edgeface".into(),
            },
        );
        assert_eq!(crate::feed_head(ix.conn(), &lib()).unwrap(), head);
    }

    #[test]
    fn a_person_names_who_changed_them_last_and_when() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        j.person("bob", "Bob");
        let changed = |ix: &Index, id: &str| -> (String, String) {
            ix.conn()
                .query_row("SELECT changed_at, changed_by FROM person WHERE person_id = ?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap()
        };
        let at = |seq: u64| Timestamp::from_unix_seconds(1_800_000_000 + seq as i64).to_string();
        assert_eq!(changed(&ix, "anna"), (at(1), "user:a".into()));
        j.send(
            "user:b",
            Op::FaceAssign {
                person_id: "anna".into(),
                faces: vec![face("gone", 1)],
            },
        );
        assert_eq!(
            changed(&ix, "anna"),
            (at(j.seq), "user:b".into()),
            "even when every face is gone"
        );
        j.send(
            "user:c",
            Op::PersonMerge {
                person_id: "bob".into(),
                into: "anna".into(),
            },
        );
        assert_eq!(changed(&ix, "anna"), (at(j.seq), "user:c".into()));
    }

    #[test]
    fn a_person_of_another_library_is_no_person_of_this_one() {
        let ix = fixture();
        let other = LibraryId::from_u128(8);
        ix.conn()
            .execute(
                "INSERT INTO library (library_id, slug, name) VALUES (?1, 'other', 'Other')",
                [other.as_str()],
            )
            .unwrap();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        let record = Record {
            v: 1,
            seq: 1,
            ts: Timestamp::from_unix_seconds(1_800_000_000),
            actor: "cli".into(),
            op_id: "01JDXN00000000000000000099".into(),
            op: "person.rename".into(),
            args: json!({"person_id": "anna", "name": "Taken"}),
        };
        assert_eq!(apply_record(ix.conn(), &other, &record).unwrap().skipped_refs, 1);
        let create = Op::PersonCreate {
            person_id: "anna".into(),
            name: "Other Anna".into(),
        };
        assert!(
            validate_op(ix.conn(), &other, &create).unwrap().is_err(),
            "ids are taken across libraries"
        );
        assert_eq!(names(&ix), [("anna".into(), "Anna".into(), 0)]);
        assert!(persons(ix.conn(), &other).unwrap().is_empty());
    }

    #[test]
    fn a_live_submission_naming_no_person_a_taken_id_or_a_merge_into_oneself_is_refused() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        j.person("bob", "Bob");
        j.merge("bob", "anna");
        let c = ix.conn();
        let live = |op: Op| validate_op(c, &lib(), &op).unwrap();
        let create = |id: &str| Op::PersonCreate {
            person_id: id.into(),
            name: "X".into(),
        };
        assert!(live(create("cleo")).is_ok());
        assert!(live(create("anna")).is_err(), "a person");
        assert!(live(create("bob")).is_err(), "merged into anna");
        let merge = |a: &str, b: &str| Op::PersonMerge {
            person_id: a.into(),
            into: b.into(),
        };
        assert!(live(merge("bob", "anna")).is_err(), "bob is anna");
        assert!(live(merge("anna", "ghost")).is_err());
        assert!(live(merge("ghost", "anna")).is_err());
        let assign = |p: &str, asset: &str| Op::FaceAssign {
            person_id: p.into(),
            faces: vec![face(asset, 1)],
        };
        assert!(
            live(assign("bob", "P1")).is_ok(),
            "the old id of a merged person names the survivor"
        );
        assert!(live(assign("ghost", "P1")).is_err());
        assert!(live(assign("anna", "gone")).is_err());
        assert!(
            live(Op::PersonDelete {
                person_id: "ghost".into()
            })
            .is_err()
        );
        assert!(
            live(Op::FaceIgnore {
                faces: Vec::new(),
                value: true
            })
            .is_err(),
            "malformed"
        );
        assert!(
            live(Op::PersonRename {
                person_id: "anna".into(),
                name: "  ".into()
            })
            .is_err(),
            "malformed"
        );
        assert!(live(Op::FacesEnable { value: true }).is_ok());
        assert!(
            live(Op::FacesModel {
                model: "arcface-r100".into()
            })
            .is_ok(),
            "unknown but well formed"
        );
        assert!(live(Op::FacesModel { model: "SFace".into() }).is_err(), "malformed");
    }

    #[test]
    fn a_malformed_people_or_faces_record_is_invalid_on_replay_and_changes_nothing() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        let before = state(&ix);
        let face = json!({"asset": "P1", "box": [0, 0, 10, 10]});
        for (op, args) in [
            ("person.create", json!({"person_id": "has space", "name": "X"})),
            ("person.create", json!({"person_id": "cleo", "name": " "})),
            ("person.rename", json!({"person_id": "anna", "name": ""})),
            ("face.assign", json!({"person_id": "anna", "faces": []})),
            (
                "face.assign",
                json!({"person_id": "anna", "faces": [{"asset": "P1", "box": [9_999, 0, 2, 10]}]}),
            ),
            ("face.ignore", json!({"faces": [face], "value": "yes"})),
            ("face.skip", json!({"faces": [face]})),
            ("face.skip", json!({"faces": [], "value": true})),
            ("person.merge", json!({"person_id": "anna"})),
            ("faces.model", json!({"model": "Edge Face"})),
            ("faces.model", json!({"model": ""})),
        ] {
            assert!(j.raw(op, args.clone()).invalid, "{op} {args}");
        }
        assert_eq!(state(&ix), before);
    }

    #[test]
    fn every_people_and_faces_record_applied_twice_leaves_the_same_rows() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        let ops = [
            Op::PersonCreate {
                person_id: "anna".into(),
                name: "Anna".into(),
            },
            Op::PersonCreate {
                person_id: "bob".into(),
                name: "Bob".into(),
            },
            Op::FaceAssign {
                person_id: "bob".into(),
                faces: vec![face("P1", 1)],
            },
            Op::FaceReject {
                person_id: "anna".into(),
                faces: vec![face("P1", 1), face("P2", 1)],
            },
            Op::PersonMerge {
                person_id: "bob".into(),
                into: "anna".into(),
            },
            Op::FaceClear {
                person_id: "anna".into(),
                faces: vec![face("P2", 1)],
            },
            Op::FaceIgnore {
                faces: vec![face("P1", 2)],
                value: true,
            },
            Op::FaceSkip {
                faces: vec![face("P1", 3), face("P2", 1)],
                value: true,
            },
            Op::FaceAssign {
                person_id: "anna".into(),
                faces: vec![face("P1", 3)],
            },
            Op::FaceSkip {
                faces: vec![face("P2", 1)],
                value: false,
            },
            Op::PersonRename {
                person_id: "bob".into(),
                name: "Anna B".into(),
            },
            Op::FacesEnable { value: true },
            Op::FacesModel {
                model: "edgeface".into(),
            },
            Op::PersonDelete {
                person_id: "anna".into(),
            },
        ];
        for op in ops {
            j.seq += 1;
            let record = Record {
                v: 1,
                seq: j.seq,
                ts: Timestamp::from_unix_seconds(1_800_000_000 + j.seq as i64),
                actor: "user:a".into(),
                op_id: format!("01JDXN{:020}", j.seq),
                op: op.name().into(),
                args: op.args(),
            };
            apply_record(ix.conn(), &lib(), &record).unwrap();
            let once = crate::dump(ix.conn()).unwrap();
            apply_record(ix.conn(), &lib(), &record).unwrap();
            assert_eq!(crate::dump(ix.conn()).unwrap(), once, "{}", op.name());
        }
    }

    #[test]
    fn people_are_listed_by_name_with_their_assigned_faces_outside_the_trash() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("c", "Cleo");
        j.person("a", "anna");
        j.person("b", "Bob");
        // P2 is in the trash; a rejection is no face of the person.
        j.assign("a", vec![face("P1", 1), face("P1", 2), face("P2", 1)]);
        j.reject("a", vec![face("P1", 3)]);
        j.assign("b", vec![face("P2", 2)]);
        assert_eq!(
            names(&ix),
            [
                ("a".into(), "anna".into(), 2),
                ("b".into(), "Bob".into(), 0),
                ("c".into(), "Cleo".into(), 0)
            ]
        );
    }

    #[test]
    fn the_decisions_on_some_assets_are_those_of_the_library_on_those_assets_in_the_trash_too() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.person("anna", "Anna");
        j.assign("anna", vec![face("P1", 1), face("P2", 1)]);
        j.send(
            "user:a",
            Op::FaceIgnore {
                faces: vec![face("P2", 3)],
                value: true,
            },
        );
        let c = ix.conn();
        let on = face_decisions_on(c, &lib(), &["P2".into(), "nope".into(), "P2".into()]).unwrap();
        assert_eq!(on.decisions.len(), 1);
        assert_eq!((on.decisions[0].face.asset.as_str(), on.decisions[0].verdict), ("P2", Assign));
        assert_eq!(on.ignored, [face("P2", 3)]);
        assert_eq!(face_decisions(c, &lib()).unwrap().decisions.len(), 2);
        assert_eq!(
            face_decisions_on(c, &LibraryId::from_u128(8), &["P1".into()]).unwrap(),
            FaceDecisions::default()
        );
    }

    fn rating(ix: &Index, asset: &str) -> Option<u8> {
        crate::asset_detail(ix.conn(), &lib(), asset).unwrap().unwrap().rating
    }

    #[test]
    fn a_rating_from_one_to_five_is_the_assets_until_it_is_cleared() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        assert_eq!(rating(&ix, "P1"), None);
        for value in 1..=5u8 {
            let applied = j.raw("field.set", json!({"asset": "P1", "name": "rating", "value": value}));
            assert_eq!(applied, Applied::default());
            assert_eq!(rating(&ix, "P1"), Some(value));
        }
        j.raw("field.set", json!({"asset": "P2", "name": "rating", "value": 2}));
        j.raw("field.clear", json!({"asset": "P1", "name": "rating"}));
        assert_eq!((rating(&ix, "P1"), rating(&ix, "P2")), (None, Some(2)));
    }

    #[test]
    fn a_rating_that_is_not_an_integer_from_one_to_five_is_refused_live_and_invalid_on_replay() {
        let ix = fixture();
        let mut j = Journal { ix: &ix, seq: 0 };
        j.raw("field.set", json!({"asset": "P1", "name": "rating", "value": 3}));
        let before = state(&ix);
        for bad in [
            json!(0),
            json!(6),
            json!(-1),
            json!(2.5),
            json!(4.0),
            json!("4"),
            json!(null),
            json!(true),
            json!([4]),
            json!({"value": 4}),
        ] {
            let args = json!({"asset": "P1", "name": "rating", "value": bad});
            let op = Op::parse("field.set", &args).unwrap().unwrap();
            assert!(validate_op(ix.conn(), &lib(), &op).unwrap().is_err(), "{bad}");
            assert!(j.raw("field.set", args).invalid, "{bad}");
        }
        assert_eq!(state(&ix), before);
        assert_eq!(rating(&ix, "P1"), Some(3));
    }
}

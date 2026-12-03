//! The single place where a journal record changes the index.

use crate::feed::{ChangeKind, stamp};
use crate::{IndexError, Result, resolve_alias, resolve_asset, source};
use fotela_protocol::journal::field;
use fotela_protocol::{AccountId, LibraryId, LocalDateTime, Op, Record};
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

/// The only level an album grant may carry so far.
const READER: &str = "reader";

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
        Op::AlbumRevoke { album_id, account_id } => {
            if AccountId::parse(account_id).is_err() {
                Err(format!("{account_id:?} is not an account id"))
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
                .prepare_cached("UPDATE album SET shared = ?3 WHERE album_id = ?1 AND library_id = ?2")?
                .execute(params![album_id, lib.as_str(), *shared as i64])?;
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
            conn.prepare_cached(
                "INSERT INTO album_grant (album_id, account_id, level) VALUES (?1, ?2, ?3)
                 ON CONFLICT (album_id, account_id) DO UPDATE SET level = excluded.level",
            )?
            .execute(params![album_id, account_id, level])?;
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
            conn.prepare_cached("DELETE FROM album_grant WHERE album_id = ?1 AND account_id = ?2")?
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Index, album_by_id, album_shown, albums, albums_shown_holding, asset_shown, shown_albums};
    use fotela_protocol::Timestamp;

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
}

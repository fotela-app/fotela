//! What changed, and since when (design doc §31).
//!
//! Every asset and album has a stamp, taken from a counter of its library
//! each time [`crate::put_sidecar`] or [`crate::apply_record`] touches it, and
//! an asset when its place names come, change or go ([`crate::put_places`],
//! [`crate::clear_looked`]). Nothing else stamps. The tables are a cache outside the canonical dump: a
//! rebuild stamps in another order than live changes did.

use crate::Result;
use fotela_protocol::LibraryId;
use rusqlite::{Connection, OptionalExtension, params};

/// What a stamp is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChangeKind {
    Asset,
    Album,
}

impl ChangeKind {
    fn code(self) -> i64 {
        match self {
            Self::Asset => 0,
            Self::Album => 1,
        }
    }
}

/// Something that changed. Whether it still exists is for the other tables to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub rev: u64,
    pub kind: ChangeKind,
    pub id: String,
}

/// Record that `id` changed. In the transaction that changes it.
pub(crate) fn stamp(conn: &Connection, lib: &LibraryId, kind: ChangeKind, id: &str) -> Result<()> {
    let rev: i64 = conn
        .prepare_cached(
            "INSERT INTO feed_head (library_id, rev) VALUES (?1, 1)
             ON CONFLICT (library_id) DO UPDATE SET rev = rev + 1 RETURNING rev",
        )?
        .query_row([lib.as_str()], |r| r.get(0))?;
    conn.prepare_cached(
        "INSERT INTO feed_change (library_id, kind, id, rev) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (library_id, kind, id) DO UPDATE SET rev = excluded.rev",
    )?
    .execute(params![lib.as_str(), kind.code(), id, rev])?;
    Ok(())
}

/// The last stamp given in a library; 0 when there is none.
pub fn feed_head(conn: &Connection, lib: &LibraryId) -> Result<u64> {
    let rev: Option<i64> = conn
        .prepare_cached("SELECT rev FROM feed_head WHERE library_id = ?1")?
        .query_row([lib.as_str()], |r| r.get(0))
        .optional()?;
    Ok(rev.unwrap_or(0) as u64)
}

/// Record that a writer has opened this index: stamps from here on belong to
/// `open_id`, which must never have been used before.
pub fn open_feed(conn: &Connection, lib: &LibraryId, open_id: &str) -> Result<()> {
    let first = feed_head(conn, lib)? + 1;
    conn.execute(
        "INSERT INTO feed_open (library_id, open_id, first_rev) VALUES (?1, ?2, ?3)",
        params![lib.as_str(), open_id, first as i64],
    )?;
    Ok(())
}

/// The open that stamps now; `None` when no writer has opened this index.
pub fn newest_open(conn: &Connection, lib: &LibraryId) -> Result<Option<String>> {
    Ok(conn
        .prepare_cached("SELECT open_id FROM feed_open WHERE library_id = ?1 ORDER BY n DESC LIMIT 1")?
        .query_row([lib.as_str()], |r| r.get(0))
        .optional()?)
}

/// Whether what follows stamp `rev`, as a client heard of it during
/// `open_id`, is all known here: this index must have seen that open, and the
/// open must have got that far in it. An index rebuilt since, or put back
/// from an older copy, or that lost its last transaction, fails one or the other.
pub fn can_continue(conn: &Connection, lib: &LibraryId, open_id: &str, rev: u64) -> Result<bool> {
    let n: Option<i64> = conn
        .prepare_cached("SELECT n FROM feed_open WHERE library_id = ?1 AND open_id = ?2")?
        .query_row(params![lib.as_str(), open_id], |r| r.get(0))
        .optional()?;
    let Some(n) = n else { return Ok(false) };
    let next: Option<i64> = conn
        .prepare_cached("SELECT first_rev FROM feed_open WHERE library_id = ?1 AND n > ?2 ORDER BY n LIMIT 1")?
        .query_row(params![lib.as_str(), n], |r| r.get(0))
        .optional()?;
    let reached = match next {
        Some(first) => first as u64 - 1,
        None => feed_head(conn, lib)?,
    };
    Ok(rev <= reached)
}

/// The title of an album; `None` when the library has no such album.
pub fn album(conn: &Connection, lib: &LibraryId, album_id: &str) -> Result<Option<String>> {
    Ok(conn
        .prepare_cached("SELECT title FROM album WHERE library_id = ?1 AND album_id = ?2")?
        .query_row(params![lib.as_str(), album_id], |r| r.get(0))
        .optional()?)
}

/// At most `limit` things that changed after stamp `rev`, in the order they
/// last changed.
pub fn changes_after(conn: &Connection, lib: &LibraryId, rev: u64, limit: u32) -> Result<Vec<Change>> {
    let mut stmt =
        conn.prepare_cached("SELECT rev, kind, id FROM feed_change WHERE library_id = ?1 AND rev > ?2 ORDER BY rev LIMIT ?3")?;
    // A stamp no index can have reached is after everything.
    let after = i64::try_from(rev).unwrap_or(i64::MAX);
    let rows = stmt
        .query_map(params![lib.as_str(), after, limit], |r| {
            Ok(Change {
                rev: r.get::<_, i64>(0)? as u64,
                kind: if r.get::<_, i64>(1)? == ChangeKind::Album.code() {
                    ChangeKind::Album
                } else {
                    ChangeKind::Asset
                },
                id: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Index, IndexError, PutOutcome, SidecarFile, apply_record, dump, put_sidecar};
    use fotela_protocol::sidecar::role;
    use fotela_protocol::{AssetId, BlobEntry, ContentHash, Locator, Record, Sidecar, SidecarKey, Timestamp};
    use serde_json::{Value, json};

    fn lib() -> LibraryId {
        LibraryId::from_u128(7)
    }

    fn other() -> LibraryId {
        LibraryId::from_u128(8)
    }

    fn index() -> Index {
        let ix = Index::create_in_memory().unwrap();
        for (id, slug) in [(lib(), "family"), (other(), "other")] {
            ix.conn()
                .execute(
                    "INSERT INTO library (library_id, slug, name) VALUES (?1, ?2, ?2)",
                    params![id.as_str(), slug],
                )
                .unwrap();
        }
        ix
    }

    fn sidecar(n: u8) -> (SidecarKey, SidecarFile) {
        let sidecar = Sidecar {
            v: 1,
            asset_id: AssetId::from_u128(u128::from(n)),
            imported_at: Timestamp::parse("2026-11-25T08:12:44Z").unwrap(),
            extractor: 3,
            blobs: vec![BlobEntry {
                role: role::PRIMARY.to_owned(),
                content_hash: ContentHash::from_bytes(&[n; 32]),
                size: 1,
                mime: "image/jpeg".to_owned(),
                locator: Locator::from_raw(format!("p:{n}")),
                original_name: None,
            }],
            exif: Default::default(),
            sources: Vec::new(),
            extra: Default::default(),
        };
        (
            SidecarKey::from_raw(format!("{n}.json")),
            SidecarFile::Asset(Box::new(sidecar)),
        )
    }

    fn put(conn: &Connection, library: &LibraryId, n: u8) -> String {
        let (key, file) = sidecar(n);
        assert_eq!(put_sidecar(conn, library, &key, &file).unwrap(), PutOutcome::Stored);
        AssetId::from_u128(u128::from(n)).to_string()
    }

    fn apply(conn: &Connection, library: &LibraryId, op: &str, args: Value) {
        let seq = crate::applied_seq(conn, library).unwrap() + 1;
        let record = Record {
            v: 1,
            seq,
            ts: Timestamp::parse("2026-11-26T08:00:00Z").unwrap(),
            actor: "user:test".into(),
            op_id: format!("op-{seq}"),
            op: op.into(),
            args,
        };
        let applied = apply_record(conn, library, &record).unwrap();
        assert!(!applied.unknown_op && !applied.invalid, "{op}");
    }

    /// What `f` stamped, without the numbers, sorted.
    fn stamped(conn: &Connection, f: impl FnOnce()) -> Vec<(ChangeKind, String)> {
        let before = feed_head(conn, &lib()).unwrap();
        f();
        let mut found: Vec<_> = changes_after(conn, &lib(), before, 100)
            .unwrap()
            .into_iter()
            .map(|c| (c.kind, c.id))
            .collect();
        found.sort();
        found
    }

    fn asset(id: &str) -> (ChangeKind, String) {
        (ChangeKind::Asset, id.to_owned())
    }

    fn album(id: &str) -> (ChangeKind, String) {
        (ChangeKind::Album, id.to_owned())
    }

    #[test]
    fn an_import_stamps_its_asset() {
        let ix = index();
        let c = ix.conn();
        let a = AssetId::from_u128(1).to_string();
        assert_eq!(stamped(c, || drop(put(c, &lib(), 1))), [asset(&a)]);
        assert_eq!(
            stamped(c, || drop(put(c, &lib(), 1))),
            [asset(&a)],
            "and again when rewritten"
        );
    }

    #[test]
    fn a_sidecar_that_is_refused_stamps_nothing() {
        let ix = index();
        let c = ix.conn();
        put(c, &lib(), 1);
        let (_, file) = sidecar(1);
        let found = stamped(c, || {
            let outcome = put_sidecar(c, &lib(), &SidecarKey::from_raw("elsewhere.json"), &file).unwrap();
            assert!(matches!(outcome, PutOutcome::DuplicateAssetId { .. }));
        });
        assert_eq!(found, []);
    }

    #[test]
    fn every_operation_stamps_what_it_changes() {
        let ix = index();
        let c = ix.conn();
        let (a, b) = (put(c, &lib(), 1), put(c, &lib(), 2));
        put(c, &lib(), 3);
        let run = |op: &str, args: Value| stamped(c, || apply(c, &lib(), op, args));
        let both = [asset(&a), asset(&b)];
        assert_eq!(run("tag.add", json!({"assets": [a, b], "tag": "Beach"})), both);
        assert_eq!(run("tag.remove", json!({"assets": [a, b], "tag": "Beach"})), both);
        assert_eq!(run("favorite.set", json!({"assets": [a, b], "value": true})), both);
        assert_eq!(run("asset.trash", json!({"assets": [a, b]})), both);
        assert_eq!(run("asset.restore", json!({"assets": [a, b]})), both);
        let field = |asset: &str| json!({"asset": asset, "name": "title", "value": "T"});
        assert_eq!(run("field.set", field(&a)), [asset(&a)]);
        assert_eq!(run("field.clear", json!({"asset": a, "name": "title"})), [asset(&a)]);
        assert_eq!(run("album.create", json!({"album_id": "A1", "title": "One"})), [album("A1")]);
        assert_eq!(run("album.rename", json!({"album_id": "A1", "title": "Two"})), [album("A1")]);
        assert_eq!(run("album.add", json!({"album_id": "A1", "assets": [a, b]})), both);
        assert_eq!(run("album.remove", json!({"album_id": "A1", "assets": [b]})), [asset(&b)]);
        // What does nothing says nothing.
        assert_eq!(run("album.create", json!({"album_id": "A1", "title": "Again"})), []);
        assert_eq!(run("album.rename", json!({"album_id": "none", "title": "X"})), []);
        assert_eq!(run("album.add", json!({"album_id": "none", "assets": [a]})), []);
        assert_eq!(run("tag.add", json!({"assets": ["no-such-asset"], "tag": "Beach"})), []);
    }

    #[test]
    fn deleting_an_album_stamps_the_assets_that_were_in_it() {
        let ix = index();
        let c = ix.conn();
        let (a, b) = (put(c, &lib(), 1), put(c, &lib(), 2));
        apply(c, &lib(), "album.create", json!({"album_id": "A1", "title": "One"}));
        apply(c, &lib(), "album.add", json!({"album_id": "A1", "assets": [a]}));
        let found = stamped(c, || apply(c, &lib(), "album.delete", json!({"album_id": "A1"})));
        assert_eq!(found, [asset(&a), album("A1")]);
        let _ = b;
    }

    #[test]
    fn a_purge_leaves_a_gone_entry() {
        let ix = index();
        let c = ix.conn();
        let a = put(c, &lib(), 1);
        let found = stamped(c, || {
            apply(c, &lib(), "asset.purge", json!({"asset": a, "content_hashes": []}));
        });
        assert_eq!(found, [asset(&a)]);
        assert!(
            !c.prepare("SELECT 1 FROM asset WHERE asset_id = ?1")
                .unwrap()
                .exists([&a])
                .unwrap()
        );
    }

    #[test]
    fn a_merged_away_id_is_stamped_and_operations_on_it_stamp_the_kept_asset() {
        let ix = index();
        let c = ix.conn();
        let kept = put(c, &lib(), 1);
        let absorbed = AssetId::from_u128(2);
        let stub = SidecarFile::parse(format!(r#"{{"v":1,"asset_id":"{absorbed}","merged_into":"{kept}"}}"#).as_bytes()).unwrap();
        let found = stamped(c, || {
            put_sidecar(c, &lib(), &SidecarKey::from_raw("2.json"), &stub).unwrap();
        });
        assert_eq!(found, [asset(absorbed.as_str())]);
        let found = stamped(c, || {
            apply(c, &lib(), "favorite.set", json!({"assets": [absorbed], "value": true}))
        });
        assert_eq!(found, [asset(&kept)]);
    }

    #[test]
    fn each_thing_is_listed_once_in_the_order_it_last_changed() {
        let ix = index();
        let c = ix.conn();
        let (a, b) = (put(c, &lib(), 1), put(c, &lib(), 2));
        apply(c, &lib(), "favorite.set", json!({"assets": [a], "value": true}));
        let ids = |rev, limit| -> Vec<String> {
            changes_after(c, &lib(), rev, limit)
                .unwrap()
                .into_iter()
                .map(|x| x.id)
                .collect()
        };
        assert_eq!(ids(0, 100), [b.as_str(), a.as_str()]);
        assert_eq!(ids(0, 1), [b.as_str()]);
        assert_eq!(ids(2, 100), [a.as_str()]);
        assert_eq!(ids(3, 100), Vec::<String>::new());
        assert_eq!(ids(u64::MAX, 100), Vec::<String>::new());
    }

    #[test]
    fn a_rolled_back_transaction_leaves_no_stamp() {
        let ix = index();
        put(ix.conn(), &lib(), 1);
        let before = feed_head(ix.conn(), &lib()).unwrap();
        let failed: std::result::Result<(), IndexError> = ix.tx(|conn| {
            put(conn, &lib(), 2);
            Err(IndexError::Other("no".into()))
        });
        assert!(failed.is_err());
        assert_eq!(feed_head(ix.conn(), &lib()).unwrap(), before);
        assert_eq!(changes_after(ix.conn(), &lib(), before, 100).unwrap(), []);
    }

    #[test]
    fn stamps_of_one_library_do_not_move_another() {
        let ix = index();
        let c = ix.conn();
        put(c, &lib(), 1);
        put(c, &other(), 2);
        put(c, &other(), 3);
        assert_eq!(feed_head(c, &lib()).unwrap(), 1);
        assert_eq!(feed_head(c, &other()).unwrap(), 2);
        assert_eq!(changes_after(c, &lib(), 0, 100).unwrap().len(), 1);
    }

    #[test]
    fn stamps_and_opens_are_not_in_the_canonical_dump() {
        let ix = index();
        put(ix.conn(), &lib(), 1);
        let before = dump(ix.conn()).unwrap();
        open_feed(ix.conn(), &lib(), "one").unwrap();
        put(ix.conn(), &lib(), 1);
        assert_eq!(dump(ix.conn()).unwrap(), before);
    }

    #[test]
    fn a_position_is_continued_only_as_far_as_its_open_got() {
        let ix = index();
        let c = ix.conn();
        let can = |open: &str, rev| can_continue(c, &lib(), open, rev).unwrap();
        assert!(!can("one", 0), "no such open yet");
        open_feed(c, &lib(), "one").unwrap();
        assert!(can("one", 0));
        assert!(!can("one", 1));
        put(c, &lib(), 1);
        put(c, &lib(), 2);
        assert!(can("one", 2));
        open_feed(c, &lib(), "two").unwrap();
        put(c, &lib(), 3);
        assert!(can("one", 2) && !can("one", 3), "stamp 3 was not given during the first open");
        assert!(can("two", 1) && can("two", 3) && !can("two", 4));
        assert!(!can("two", u64::MAX));
        assert!(!can_continue(c, &other(), "one", 0).unwrap(), "another library's open");
        assert_eq!(newest_open(c, &lib()).unwrap().as_deref(), Some("two"));
        assert_eq!(newest_open(c, &other()).unwrap(), None);
    }

    #[test]
    fn an_album_has_a_title_only_in_its_own_library() {
        let ix = index();
        let c = ix.conn();
        apply(c, &lib(), "album.create", json!({"album_id": "A1", "title": "One"}));
        assert_eq!(album_title(c, &lib(), "A1"), Some("One".to_owned()));
        apply(c, &lib(), "album.rename", json!({"album_id": "A1", "title": "Two"}));
        assert_eq!(album_title(c, &lib(), "A1"), Some("Two".to_owned()));
        assert_eq!(album_title(c, &other(), "A1"), None);
        assert_eq!(album_title(c, &lib(), "A2"), None);
        apply(c, &lib(), "album.delete", json!({"album_id": "A1"}));
        assert_eq!(album_title(c, &lib(), "A1"), None);
    }

    fn album_title(conn: &Connection, library: &LibraryId, id: &str) -> Option<String> {
        super::album(conn, library, id).unwrap()
    }
}

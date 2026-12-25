//! What an importer from another photo service recorded, and that it did,
//! also after a person undid it. The rest of the index forgets a removed tag
//! or a deleted album; an importer that ran again would bring them back.
//!
//! Filled by [`note`], which `apply_record` calls: like every row, a function
//! of the journal.

use crate::Result;
use crate::apply::{existing_asset, fold_tag};
use fotela_protocol::{LibraryId, Op};
use rusqlite::{Connection, params};
use std::collections::BTreeSet;

const TAG: &str = "tag";
const FIELD: &str = "field";
const FAVORITE: &str = "favorite";
const ALBUM: &str = "album";

/// Whether records of this actor come from an importer: `takeout`, or
/// `migrate:` and a source's id.
pub fn brings(actor: &str) -> bool {
    actor == "takeout" || actor.strip_prefix("migrate:").is_some_and(|source| !source.is_empty())
}

/// Remember what a valid record of an importer brought.
pub(crate) fn note(conn: &Connection, lib: &LibraryId, actor: &str, op: &Op) -> Result<()> {
    let on = |assets: &[String], what: &str, detail: &str| -> Result<()> {
        for asset in assets {
            if let Some(id) = existing_asset(conn, lib, asset)? {
                conn.prepare_cached(
                    "INSERT OR IGNORE INTO brought_asset (asset_id, actor, what, detail) VALUES (?1, ?2, ?3, ?4)",
                )?
                .execute(params![id, actor, what, detail])?;
            }
        }
        Ok(())
    };
    match op {
        Op::TagAdd { assets, tag } => match fold_tag(tag) {
            Some((_, fold)) => on(assets, TAG, &fold),
            None => Ok(()),
        },
        Op::FieldSet { asset, name, .. } => on(std::slice::from_ref(asset), FIELD, name),
        Op::FavoriteSet { assets, value: true } => on(assets, FAVORITE, ""),
        // Also where the album is gone: it was said of the asset.
        Op::AlbumAdd { album_id, assets } => on(assets, ALBUM, album_id),
        Op::AlbumCreate { album_id, .. } => {
            conn.prepare_cached("INSERT OR IGNORE INTO brought_album (library_id, actor, album_id) VALUES (?1, ?2, ?3)")?
                .execute(params![lib.as_str(), actor, album_id])?;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// What one importer has recorded on an asset at any time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Brought {
    /// Case-folded.
    pub tags: BTreeSet<String>,
    pub fields: BTreeSet<String>,
    pub favorite: bool,
    /// Ids of albums it put the asset in.
    pub albums: BTreeSet<String>,
}

pub fn brought_on(conn: &Connection, asset_id: &str, actor: &str) -> Result<Brought> {
    let mut out = Brought::default();
    let mut stmt = conn.prepare_cached("SELECT what, detail FROM brought_asset WHERE asset_id = ?1 AND actor = ?2")?;
    let rows = stmt.query_map([asset_id, actor], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (what, detail) = row?;
        match what.as_str() {
            TAG => drop(out.tags.insert(detail)),
            FIELD => drop(out.fields.insert(detail)),
            FAVORITE => out.favorite = true,
            _ => drop(out.albums.insert(detail)),
        }
    }
    Ok(out)
}

/// Whether this importer ever made the album, there now or not.
pub fn brought_album(conn: &Connection, lib: &LibraryId, actor: &str, album_id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM brought_album WHERE library_id = ?1 AND actor = ?2 AND album_id = ?3")?
        .exists(params![lib.as_str(), actor, album_id])?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Index, apply_record};
    use fotela_protocol::{ContentHash, Record, Timestamp};
    use serde_json::{Value, json};

    fn lib() -> LibraryId {
        LibraryId::from_u128(7)
    }

    /// A library with the assets P1 and P2 (P2 in the trash), each one file `x.jpg` of 10 bytes.
    fn fixture() -> Index {
        let ix = Index::create_in_memory().unwrap();
        let c = ix.conn();
        c.execute(
            "INSERT INTO library (library_id, slug, name) VALUES (?1, 'family', 'Family')",
            [lib().as_str()],
        )
        .unwrap();
        for (n, id, trashed) in [(1u8, "P1", None), (2, "P2", Some("2026-02-01T00:00:00Z"))] {
            c.execute(
                "INSERT INTO asset (asset_id, library_id, sidecar_key, imported_at, sort_ts, trashed_at)
                 VALUES (?1, ?2, ?1 || '.json', '2026-01-01T00:00:00Z', 1000, ?3)",
                params![id, lib().as_str(), trashed],
            )
            .unwrap();
            c.execute(
                "INSERT INTO blob (library_id, content_hash, asset_id, role, locator, size, mime, original_name)
                 VALUES (?1, ?2, ?3, 'primary', 'p:' || ?3, 10, 'image/jpeg', 'x.jpg')",
                params![lib().as_str(), ContentHash::from_bytes(&[n; 32]).as_str(), id],
            )
            .unwrap();
        }
        ix
    }

    struct Journal<'a>(&'a Index, u64);

    impl Journal<'_> {
        fn record(&mut self, actor: &str, op: &str, args: Value) {
            self.1 += 1;
            let record = Record {
                v: 1,
                seq: self.1,
                ts: Timestamp::from_unix_seconds(1_795_593_600 + self.1 as i64),
                actor: actor.to_owned(),
                op_id: format!("op{}", self.1),
                op: op.to_owned(),
                args,
            };
            apply_record(self.0.conn(), &lib(), &record).unwrap();
        }
    }

    const ME: &str = "migrate:example";

    #[test]
    fn what_an_importer_recorded_is_known_after_a_person_undid_it() {
        let ix = fixture();
        let mut j = Journal(&ix, 0);
        j.record(ME, "tag.add", json!({"assets": ["P1"], "tag": " Beach "}));
        j.record(
            ME,
            "field.set",
            json!({"asset": "P1", "name": "description", "value": "words"}),
        );
        j.record(ME, "favorite.set", json!({"assets": ["P1"], "value": true}));
        j.record(ME, "album.create", json!({"album_id": "m-1", "title": "Summer"}));
        j.record(ME, "album.add", json!({"album_id": "m-1", "assets": ["P1"]}));
        assert!(crate::in_album(ix.conn(), "m-1", "P1").unwrap());

        j.record("user:a", "tag.remove", json!({"assets": ["P1"], "tag": "beach"}));
        j.record("user:a", "field.clear", json!({"asset": "P1", "name": "description"}));
        j.record("user:a", "favorite.set", json!({"assets": ["P1"], "value": false}));
        j.record("user:a", "album.remove", json!({"album_id": "m-1", "assets": ["P1"]}));
        assert!(!crate::in_album(ix.conn(), "m-1", "P1").unwrap());
        j.record("user:a", "album.delete", json!({"album_id": "m-1"}));

        let one = |s: &str| BTreeSet::from([s.to_owned()]);
        assert_eq!(
            brought_on(ix.conn(), "P1", ME).unwrap(),
            Brought {
                tags: one("beach"),
                fields: one("description"),
                favorite: true,
                albums: one("m-1"),
            }
        );
        assert!(brought_album(ix.conn(), &lib(), ME, "m-1").unwrap());
        // It is this importer's, not another's, and P1's, not P2's.
        assert_eq!(brought_on(ix.conn(), "P1", "takeout").unwrap(), Brought::default());
        assert_eq!(brought_on(ix.conn(), "P2", ME).unwrap(), Brought::default());
        assert!(!brought_album(ix.conn(), &lib(), "takeout", "m-1").unwrap());
    }

    #[test]
    fn what_a_person_recorded_or_an_importer_said_in_vain_is_not_kept() {
        let ix = fixture();
        let mut j = Journal(&ix, 0);
        for actor in ["user:a", "import", "migrate:", "takeouts"] {
            assert!(!brings(actor), "{actor}");
            j.record(actor, "tag.add", json!({"assets": ["P1"], "tag": "x"}));
            j.record(actor, "album.create", json!({"album_id": "A", "title": "A"}));
        }
        // Not valid, not on, not there.
        j.record(ME, "field.set", json!({"asset": "P1", "name": "rating", "value": 9}));
        j.record(ME, "tag.add", json!({"assets": ["P1"], "tag": "  "}));
        j.record(ME, "favorite.set", json!({"assets": ["P1"], "value": false}));
        j.record(ME, "tag.add", json!({"assets": ["gone"], "tag": "x"}));
        let count = |table: &str| -> i64 {
            ix.conn()
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!((count("brought_asset"), count("brought_album")), (0, 0));
    }

    #[test]
    fn what_was_said_of_a_merged_id_is_kept_on_the_asset_it_was_merged_into() {
        let ix = fixture();
        ix.conn()
            .execute(
                "INSERT INTO asset_alias (alias_id, library_id, asset_id, sidecar_key) VALUES ('V1', ?1, 'P1', 'V1.json')",
                [lib().as_str()],
            )
            .unwrap();
        let mut j = Journal(&ix, 0);
        j.record(ME, "tag.add", json!({"assets": ["V1"], "tag": "x"}));
        assert!(brought_on(ix.conn(), "P1", ME).unwrap().tags.contains("x"));
        assert_eq!(brought_on(ix.conn(), "V1", ME).unwrap(), Brought::default());
    }

    #[test]
    fn an_album_that_is_not_there_is_still_remembered_as_said_of_the_asset_and_only_once() {
        let ix = fixture();
        let mut j = Journal(&ix, 0);
        for _ in 0..2 {
            // The same record again.
            j.1 = 0;
            j.record(ME, "album.add", json!({"album_id": "gone", "assets": ["P1"]}));
        }
        assert!(brought_on(ix.conn(), "P1", ME).unwrap().albums.contains("gone"));
        let rows: i64 = ix
            .conn()
            .query_row("SELECT count(*) FROM brought_asset", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1);
    }

    #[test]
    fn a_purge_takes_what_was_brought_to_the_asset() {
        let ix = fixture();
        let mut j = Journal(&ix, 0);
        j.record(ME, "tag.add", json!({"assets": ["P1", "P2"], "tag": "x"}));
        j.record("user:a", "asset.purge", json!({"asset": "P1", "content_hashes": []}));
        assert_eq!(brought_on(ix.conn(), "P1", ME).unwrap(), Brought::default());
        assert!(brought_on(ix.conn(), "P2", ME).unwrap().tags.contains("x"));
    }

    #[test]
    fn a_file_is_found_by_name_and_size_in_the_trash_too() {
        let ix = fixture();
        let found = crate::blobs_named(ix.conn(), &lib(), "x.jpg", 10).unwrap();
        let of: Vec<(&str, bool)> = found.iter().map(|f| (f.asset_id.as_str(), f.trashed)).collect();
        assert_eq!(of, [("P1", false), ("P2", true)]);
        assert!(crate::blobs_named(ix.conn(), &lib(), "x.jpg", 11).unwrap().is_empty());
        let plan: String = ix
            .conn()
            .query_row(
                "EXPLAIN QUERY PLAN SELECT 1 FROM blob WHERE library_id = 'a' AND original_name = 'b' AND size = 1",
                [],
                |r| r.get(3),
            )
            .unwrap();
        assert!(plan.contains("blob_named"), "found without going through every file: {plan}");
        assert!(crate::blobs_named(ix.conn(), &lib(), "X.jpg", 10).unwrap().is_empty());
        assert!(
            crate::blobs_named(ix.conn(), &LibraryId::from_u128(8), "x.jpg", 10)
                .unwrap()
                .is_empty()
        );
    }
}

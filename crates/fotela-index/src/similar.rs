//! What the search for similar photos asks of the index.

use crate::{IndexError, Result, source};
use fotela_protocol::{ContentHash, LibraryId, LocalDateTime, sidecar::role};
use rusqlite::{Connection, params};
use std::collections::{HashMap, HashSet};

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

/// One decision that photos stay together (`asset.distinct`), as it stands now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Distinct {
    pub distinct_id: String,
    /// The journal number of the record that made it.
    pub seq: u64,
    pub at: String,
    pub actor: String,
    /// Two or more, sorted.
    pub assets: Vec<String>,
}

/// The decisions of a library, in the order they were made.
pub fn distinct_sets(conn: &Connection, lib: &LibraryId) -> Result<Vec<Distinct>> {
    let mut stmt = conn.prepare_cached(
        "SELECT s.distinct_id, s.seq, s.at, s.actor, a.asset_id
         FROM distinct_set s JOIN distinct_asset a USING (library_id, distinct_id)
         WHERE s.library_id = ?1 ORDER BY s.seq, a.asset_id",
    )?;
    let mut rows = stmt.query([lib.as_str()])?;
    let mut out: Vec<Distinct> = Vec::new();
    while let Some(r) = rows.next()? {
        let distinct_id: String = r.get(0)?;
        let asset = r.get(4)?;
        match out.last_mut() {
            Some(last) if last.distinct_id == distinct_id => last.assets.push(asset),
            _ => out.push(Distinct {
                distinct_id,
                seq: r.get::<_, i64>(1)? as u64,
                at: r.get(2)?,
                actor: r.get(3)?,
                assets: vec![asset],
            }),
        }
    }
    Ok(out)
}

/// The groups of photos kept together, the newest first: of each, the decisions that hold exactly
/// its photos, in the order they were made. The first says when it was kept and by whom.
pub fn kept_groups(conn: &Connection, lib: &LibraryId) -> Result<Vec<Vec<Distinct>>> {
    let mut groups: Vec<Vec<Distinct>> = Vec::new();
    let mut places: HashMap<Vec<String>, usize> = HashMap::new();
    for set in distinct_sets(conn, lib)? {
        match places.get(&set.assets) {
            Some(&at) => groups[at].push(set),
            None => {
                places.insert(set.assets.clone(), groups.len());
                groups.push(vec![set]);
            }
        }
    }
    groups.reverse();
    Ok(groups)
}

/// The journal number of the last decision that holds two or more of `assets`, or 0: whoever was
/// shown these photos knows by it whether someone decided about them since.
pub fn distinct_about(conn: &Connection, lib: &LibraryId, assets: &[String]) -> Result<u64> {
    let mut held: HashMap<(i64, String), usize> = HashMap::new();
    // The `+` keeps SQLite on the index by asset: by library it would read every decision there is,
    // once for each photo.
    let mut stmt = conn.prepare_cached(
        "SELECT s.seq, s.distinct_id FROM distinct_asset a JOIN distinct_set s USING (library_id, distinct_id)
         WHERE +a.library_id = ?1 AND a.asset_id = ?2",
    )?;
    for asset in assets.iter().collect::<HashSet<_>>() {
        for row in stmt.query_map(params![lib.as_str(), asset], |r| Ok((r.get(0)?, r.get(1)?)))? {
            *held.entry(row?).or_default() += 1;
        }
    }
    let last = held.into_iter().filter(|(_, n)| *n >= 2).map(|((seq, _), _)| seq).max();
    Ok(last.unwrap_or(0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Applied, Index, apply_record, dump, validate_op};
    use fotela_protocol::{Op, Record, Timestamp};

    const D1: &str = "01JDXV00000000000000000001";
    const D2: &str = "01JDXV00000000000000000002";
    const D3: &str = "01JDXV00000000000000000003";

    fn lib() -> LibraryId {
        LibraryId::from_u128(7)
    }

    /// A library with these assets, each a JPEG of 4000 by 3000 pixels.
    fn library(assets: &[&str]) -> Index {
        let ix = Index::create_in_memory().unwrap();
        let c = ix.conn();
        c.execute(
            "INSERT INTO library (library_id, slug, name) VALUES (?1, 'family', 'Family')",
            [lib().as_str()],
        )
        .unwrap();
        for id in assets {
            c.execute(
                "INSERT INTO asset (asset_id, library_id, sidecar_key, imported_at, sort_ts, captured_local, width, height)
                 VALUES (?1, ?2, ?1 || '.json', '2026-01-01T00:00:00Z', 1000, '2020-01-01T00:00:00', 4000, 3000)",
                params![id, lib().as_str()],
            )
            .unwrap();
            c.execute(
                "INSERT INTO blob (library_id, content_hash, asset_id, role, locator, size, mime, original_name)
                 VALUES (?1, ?2, ?3, 'primary', 'p:' || ?3, 10, 'image/jpeg', ?3 || '.jpg')",
                params![lib().as_str(), ContentHash::from_bytes(&[id.as_bytes()[1]; 32]).as_str(), id],
            )
            .unwrap();
        }
        ix
    }

    fn keep(distinct_id: &str, assets: &[&str]) -> Op {
        Op::AssetDistinct {
            distinct_id: distinct_id.into(),
            assets: assets.iter().map(|a| a.to_string()).collect(),
        }
    }

    fn clear(distinct_id: &str) -> Op {
        Op::AssetDistinctClear {
            distinct_id: distinct_id.into(),
        }
    }

    fn purge(asset: &str) -> Op {
        Op::AssetPurge {
            asset: asset.into(),
            content_hashes: Vec::new(),
        }
    }

    fn apply(ix: &Index, seq: u64, op: &Op) -> Applied {
        let record = Record {
            v: 1,
            seq,
            ts: Timestamp::from_unix_seconds(1_800_000_000 + seq as i64),
            actor: "user:a".into(),
            op_id: format!("01JDXN{seq:020}"),
            op: op.name().into(),
            args: op.args(),
        };
        apply_record(ix.conn(), &lib(), &record).unwrap()
    }

    fn kept(ix: &Index) -> Vec<(String, u64, Vec<String>)> {
        let sets = distinct_sets(ix.conn(), &lib()).unwrap();
        sets.into_iter().map(|d| (d.distinct_id, d.seq, d.assets)).collect()
    }

    fn set(distinct_id: &str, seq: u64, assets: &[&str]) -> (String, u64, Vec<String>) {
        (distinct_id.into(), seq, assets.iter().map(|a| a.to_string()).collect())
    }

    fn about(ix: &Index, assets: &[&str]) -> u64 {
        let assets: Vec<String> = assets.iter().map(|a| a.to_string()).collect();
        distinct_about(ix.conn(), &lib(), &assets).unwrap()
    }

    #[test]
    fn photos_kept_together_are_remembered_with_when_and_by_whom() {
        let ix = library(&["P1", "P2", "P3"]);
        assert_eq!(apply(&ix, 1, &keep(D1, &["P2", "P1"])), Applied::default());
        assert_eq!(
            distinct_sets(ix.conn(), &lib()).unwrap(),
            [Distinct {
                distinct_id: D1.into(),
                seq: 1,
                at: Timestamp::from_unix_seconds(1_800_000_001).to_string(),
                actor: "user:a".into(),
                assets: vec!["P1".into(), "P2".into()],
            }]
        );
        assert!(distinct_sets(ix.conn(), &LibraryId::from_u128(8)).unwrap().is_empty());
    }

    #[test]
    fn two_decisions_with_the_same_photos_are_one_kept_group() {
        let ix = library(&["P1", "P2", "P3"]);
        apply(&ix, 1, &keep(D1, &["P1", "P2"]));
        apply(&ix, 2, &keep(D2, &["P2", "P3"]));
        apply(&ix, 3, &keep(D3, &["P2", "P1"]));
        let groups = kept_groups(ix.conn(), &lib()).unwrap();
        let ids: Vec<Vec<&str>> = groups
            .iter()
            .map(|g| g.iter().map(|d| d.distinct_id.as_str()).collect())
            .collect();
        assert_eq!(ids, [vec![D2], vec![D1, D3]]);
    }

    #[test]
    fn the_last_decision_about_two_or_more_of_the_photos_is_the_one_named() {
        let ix = library(&["P1", "P2", "P3"]);
        apply(&ix, 1, &keep(D1, &["P1", "P2"]));
        apply(&ix, 2, &keep(D2, &["P2", "P3"]));
        assert_eq!(about(&ix, &["P1", "P2"]), 1);
        assert_eq!(about(&ix, &["P1", "P2", "P3"]), 2);
        assert_eq!(about(&ix, &["P1", "P3"]), 0, "no decision holds both");
        assert_eq!(about(&ix, &["P1", "P1"]), 0);
    }

    #[test]
    fn clearing_takes_back_that_decision_and_no_other() {
        let ix = library(&["P1", "P2", "P3"]);
        apply(&ix, 1, &keep(D1, &["P1", "P2", "P3"]));
        apply(&ix, 2, &keep(D2, &["P1", "P2"]));
        apply(&ix, 3, &clear(D2));
        assert_eq!(kept(&ix), [set(D1, 1, &["P1", "P2", "P3"])]);
        assert_eq!(apply(&ix, 4, &clear(D2)), Applied::default());
        assert_eq!(kept(&ix).len(), 1);
    }

    #[test]
    fn a_later_record_with_the_same_id_replaces_the_set() {
        let ix = library(&["P1", "P2", "P3"]);
        apply(&ix, 1, &keep(D1, &["P1", "P2"]));
        apply(&ix, 2, &keep(D1, &["P2", "P3"]));
        assert_eq!(kept(&ix), [set(D1, 2, &["P2", "P3"])]);
        // Of these one is gone, so the decision is too, as it would be had the purge come later.
        assert_eq!(apply(&ix, 3, &keep(D1, &["P1", "gone"])).skipped_refs, 1);
        assert!(kept(&ix).is_empty());
    }

    #[test]
    fn a_live_id_in_use_is_refused() {
        let ix = library(&["P1", "P2", "P3"]);
        let check = |op: &Op| validate_op(ix.conn(), &lib(), op).unwrap();
        assert!(check(&clear(D1)).is_err(), "nothing to take back");
        assert!(check(&keep(D1, &["P1", "P2"])).is_ok());
        apply(&ix, 1, &keep(D1, &["P1", "P2"]));
        assert!(check(&keep(D1, &["P2", "P3"])).is_err());
        assert!(check(&keep(D2, &["P2", "P3"])).is_ok());
        assert!(check(&keep(D2, &["P2", "nobody"])).is_err());
        assert!(check(&keep(D2, &["P2"])).is_err());
        assert!(check(&clear(D1)).is_ok());
    }

    #[test]
    fn a_purged_photo_leaves_its_decisions() {
        let ix = library(&["P1", "P2", "P3"]);
        apply(&ix, 1, &keep(D1, &["P1", "P2", "P3"]));
        apply(&ix, 2, &purge("P3"));
        assert_eq!(kept(&ix), [set(D1, 1, &["P1", "P2"])]);
    }

    #[test]
    fn a_decision_of_fewer_than_two_photos_is_gone() {
        let ix = library(&["P1", "P2", "P3"]);
        apply(&ix, 1, &keep(D1, &["P1", "P2"]));
        apply(&ix, 2, &keep(D2, &["P1", "P3"]));
        apply(&ix, 3, &purge("P2"));
        assert_eq!(kept(&ix), [set(D2, 2, &["P1", "P3"])]);
        let sets: i64 = ix
            .conn()
            .query_row("SELECT count(*) FROM distinct_set", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sets, 1, "no decision stays without its photos");
    }

    #[test]
    fn decisions_about_overlapping_photos_are_the_same_after_a_purge_and_a_rebuild() {
        let ops = [
            keep(D1, &["P1", "P2", "P3"]),
            keep(D2, &["P1", "P2"]),
            clear(D2),
            purge("P3"),
            keep(D2, &["P2", "P4"]),
            purge("P4"),
            keep(D2, &["P1", "P2"]),
        ];
        let (live, rebuilt) = (library(&["P1", "P2", "P3", "P4"]), library(&["P1", "P2"]));
        for ix in [&live, &rebuilt] {
            for (n, op) in ops.iter().enumerate() {
                apply(ix, n as u64 + 1, op);
            }
        }
        assert_eq!(kept(&live), [set(D1, 1, &["P1", "P2"]), set(D2, 7, &["P1", "P2"])]);
        let tables = |ix: &Index| dump(ix.conn()).unwrap().split_once("# distinct_set").unwrap().1.to_string();
        assert_eq!(tables(&live), tables(&rebuilt));
    }

    #[test]
    fn a_decision_of_one_library_is_left_alone_by_another() {
        let ix = library(&["P1", "P2", "P3"]);
        let other = LibraryId::from_u128(8);
        let c = ix.conn();
        c.execute(
            "INSERT INTO library (library_id, slug, name) VALUES (?1, 'other', 'Other')",
            [other.as_str()],
        )
        .unwrap();
        for id in ["Q1", "Q2"] {
            c.execute(
                "INSERT INTO asset (asset_id, library_id, sidecar_key, imported_at, sort_ts, captured_local)
                 VALUES (?1, ?2, ?1 || '.json', '2026-01-01T00:00:00Z', 1000, '2020-01-01T00:00:00')",
                params![id, other.as_str()],
            )
            .unwrap();
        }
        let there = |op: &Op| {
            let record = Record {
                v: 1,
                seq: 1,
                ts: Timestamp::from_unix_seconds(1_800_000_000),
                actor: "user:a".into(),
                op_id: "01JDXN00000000000000000000".into(),
                op: op.name().into(),
                args: op.args(),
            };
            apply_record(ix.conn(), &other, &record).unwrap()
        };
        let theirs = || distinct_sets(ix.conn(), &other).unwrap();
        // The same id in both.
        there(&keep(D1, &["Q1", "Q2"]));
        let first = theirs();
        apply(&ix, 1, &keep(D1, &["P1", "P2", "P3"]));
        apply(&ix, 2, &keep(D1, &["P1", "P2"]));
        apply(&ix, 3, &purge("P2"));
        assert!(kept(&ix).is_empty());
        assert_eq!(theirs(), first);
        apply(&ix, 4, &keep(D1, &["P1", "P3"]));
        there(&clear(D1));
        assert!(theirs().is_empty());
        assert_eq!(kept(&ix), [set(D1, 4, &["P1", "P3"])]);
        assert_eq!(distinct_about(ix.conn(), &other, &["P1".into(), "P3".into()]).unwrap(), 0);
    }

    #[test]
    fn a_merged_photo_keeps_its_decisions() {
        let ix = library(&["P1", "P2"]);
        ix.conn()
            .execute(
                "INSERT INTO asset_alias (alias_id, library_id, asset_id, sidecar_key) VALUES ('OLD', ?1, 'P1', 'old.json')",
                [lib().as_str()],
            )
            .unwrap();
        assert_eq!(apply(&ix, 1, &keep(D1, &["OLD", "P2"])), Applied::default());
        assert_eq!(kept(&ix), [set(D1, 1, &["P1", "P2"])]);
        // The two are one photo now.
        assert!(validate_op(ix.conn(), &lib(), &keep(D2, &["OLD", "P1"])).unwrap().is_err());
        apply(&ix, 2, &keep(D2, &["OLD", "P1"]));
        assert_eq!(kept(&ix).len(), 1);
    }

    #[test]
    fn photos_in_the_trash_or_waiting_and_videos_are_not_looked_at() {
        let ix = library(&["P1", "P2", "P3", "P4"]);
        for sql in [
            "UPDATE asset SET trashed_at = '2026-02-01T00:00:00Z' WHERE asset_id = 'P2'",
            "UPDATE asset SET waiting = 1 WHERE asset_id = 'P3'",
            "UPDATE blob SET mime = 'video/mp4' WHERE asset_id = 'P4'",
        ] {
            assert_eq!(ix.conn().execute(sql, []).unwrap(), 1);
        }
        let found = similar_photos(ix.conn(), &lib()).unwrap();
        assert_eq!(found.iter().map(|p| p.asset_id.as_str()).collect::<Vec<_>>(), ["P1"]);
    }

    #[test]
    fn a_photo_has_the_time_its_file_records_and_not_the_one_a_person_gave_it() {
        let ix = library(&["P1", "P2"]);
        ix.conn()
            .execute(
                r#"INSERT INTO asset_field (asset_id, name, source, value) VALUES
                   ('P1', 'captured', 1, '{"local":"2020-05-01T10:00:00","offset_min":120}'),
                   ('P1', 'captured', 2, '{"local":"2021-01-01T00:00:00"}')"#,
                [],
            )
            .unwrap();
        let found = similar_photos(ix.conn(), &lib()).unwrap();
        assert_eq!(
            found[0].taken,
            Some(Taken {
                local: LocalDateTime::parse("2020-05-01T10:00:00").unwrap(),
                offset_min: Some(120),
            })
        );
        assert_eq!(found[1].taken, None, "the time the index shows is not one the file records");
        assert_eq!((found[0].size, found[0].bytes), (Some((4000, 3000)), 10));
        assert_eq!(found[0].name.as_deref(), Some("P1.jpg"));
        assert_eq!((found[0].has_position, found[0].has_video), (false, false));
    }
}

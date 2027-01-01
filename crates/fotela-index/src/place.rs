//! Where photos were taken, as the border file and the landmark file say
//! (docs/architecture/place-names.md): for each position the file's rows, never the names. Two
//! caches outside the canonical dump, filled in after the photos are there. What is stored counts
//! only while the asset still has the position it was found for, so a changed position never shows
//! the old place.
//!
//! An app keeps its copy current through the changes feed, so whatever changes the names a photo
//! shows stamps the photo, in the same transaction.

use crate::feed::{ChangeKind, stamp};
use crate::{IndexError, Result};
use fotela_protocol::LibraryId;
use rusqlite::{Connection, OptionalExtension, params};

/// Which file positions are looked up in, each with a table of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Looked {
    Places,
    Landmarks,
}

impl Looked {
    fn table(self) -> &'static str {
        match self {
            Looked::Places => "asset_place",
            Looked::Landmarks => "asset_landmark",
        }
    }

    /// Of a row: whether it gives a name at all.
    fn named(self) -> &'static str {
        match self {
            Looked::Places => "coalesce(town, region, country) IS NOT NULL",
            Looked::Landmarks => "coalesce(landmark, sight) IS NOT NULL",
        }
    }
}

/// What was found for a position: rows of the border file `file` names. All `None` when nothing
/// holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub file: String,
    pub town: Option<i64>,
    pub region: Option<i64>,
    pub country: Option<i64>,
}

impl Placed {
    /// Whether it gives a name at all.
    pub fn is_somewhere(&self) -> bool {
        self.town.is_some() || self.region.is_some() || self.country.is_some()
    }
}

/// What was found for a position in the landmark file `file` names: its rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marked {
    pub file: String,
    pub landmark: Option<i64>,
    pub sight: Option<i64>,
}

/// An asset's position still to be looked up.
#[derive(Debug, Clone, PartialEq)]
pub struct Position {
    pub library: LibraryId,
    pub asset_id: String,
    pub lat: f64,
    pub lon: f64,
}

/// Assets with a position nothing was found for yet in the file `?1`.
fn to_look(looked: Looked) -> String {
    format!(
        "FROM asset a
         LEFT JOIN {} p ON p.asset_id = a.asset_id AND p.lat = a.lat AND p.lon = a.lon AND p.file = ?1
         WHERE a.lat IS NOT NULL AND a.lon IS NOT NULL AND p.asset_id IS NULL",
        looked.table()
    )
}

/// At most `limit` positions to look up in the file `file`, of the assets after `after`
/// (an asset id; "" for the first), by id.
pub fn positions_to_look(conn: &Connection, looked: Looked, file: &str, after: &str, limit: u32) -> Result<Vec<Position>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT a.library_id, a.asset_id, a.lat, a.lon {} AND a.asset_id > ?2 ORDER BY a.asset_id LIMIT ?3",
        to_look(looked)
    ))?;
    let rows = stmt
        .query_map(params![file, after, limit], |r| {
            Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(library, asset_id, lat, lon)| {
            Ok(Position {
                library: LibraryId::parse(&library).map_err(|e| IndexError::Other(e.to_string()))?,
                asset_id,
                lat,
                lon,
            })
        })
        .collect()
}

/// How many positions are still to be looked up in the file `file`.
pub fn positions_to_look_count(conn: &Connection, looked: Looked, file: &str) -> Result<u64> {
    let n: i64 = conn
        .prepare_cached(&format!("SELECT count(*) {}", to_look(looked)))?
        .query_row([file], |r| r.get(0))?;
    Ok(n as u64)
}

/// Whether anything found in such a file is stored.
pub fn has_looked(conn: &Connection, looked: Looked) -> Result<bool> {
    let sql = format!("SELECT EXISTS (SELECT 1 FROM {})", looked.table());
    Ok(conn.query_row(&sql, [], |r| r.get(0))?)
}

/// Store what was found in the border file. A position the asset no longer has is left for the next
/// look. The asset is stamped when it has a name now or had one before. In one transaction of the
/// caller's.
pub fn put_places(conn: &Connection, found: &[(Position, Placed)]) -> Result<()> {
    for (at, placed) in found {
        let Some(named) = before(conn, Looked::Places, at)? else {
            continue;
        };
        conn.prepare_cached(
            "INSERT OR REPLACE INTO asset_place (asset_id, library_id, lat, lon, file, town, region, country)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?
        .execute(params![
            at.asset_id,
            at.library.as_str(),
            at.lat,
            at.lon,
            placed.file,
            placed.town,
            placed.region,
            placed.country
        ])?;
        if named || placed.is_somewhere() {
            stamp(conn, &at.library, ChangeKind::Asset, &at.asset_id)?;
        }
    }
    Ok(())
}

/// [`put_places`] of what was found in the landmark file.
pub fn put_landmarks(conn: &Connection, found: &[(Position, Marked)]) -> Result<()> {
    for (at, marked) in found {
        let Some(named) = before(conn, Looked::Landmarks, at)? else {
            continue;
        };
        conn.prepare_cached(
            "INSERT OR REPLACE INTO asset_landmark (asset_id, library_id, lat, lon, file, landmark, sight)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?
        .execute(params![
            at.asset_id,
            at.library.as_str(),
            at.lat,
            at.lon,
            marked.file,
            marked.landmark,
            marked.sight
        ])?;
        if named || marked.landmark.is_some() || marked.sight.is_some() {
            stamp(conn, &at.library, ChangeKind::Asset, &at.asset_id)?;
        }
    }
    Ok(())
}

/// Whether the asset had a name before what was found at `at`, or `None` when it is no longer there.
fn before(conn: &Connection, looked: Looked, at: &Position) -> Result<Option<bool>> {
    let there = conn
        .prepare_cached("SELECT 1 FROM asset WHERE asset_id = ?1 AND library_id = ?2 AND lat = ?3 AND lon = ?4")?
        .exists(params![at.asset_id, at.library.as_str(), at.lat, at.lon])?;
    if !there {
        return Ok(None);
    }
    let sql = format!("SELECT {} FROM {} WHERE asset_id = ?1", looked.named(), looked.table());
    let named = conn
        .prepare_cached(&sql)?
        .query_row([&at.asset_id], |r| r.get(0))
        .optional()?;
    Ok(Some(named.unwrap_or(false)))
}

/// Remove at most `limit` of what was stored, stamping each asset that had a name; how many were
/// removed. In one transaction of the caller's.
pub fn clear_looked(conn: &Connection, looked: Looked, limit: u32) -> Result<usize> {
    let (table, named) = (looked.table(), looked.named());
    let rows = conn
        .prepare_cached(&format!(
            "DELETE FROM {table} WHERE asset_id IN (SELECT asset_id FROM {table} ORDER BY asset_id LIMIT ?1)
             RETURNING library_id, asset_id, {named}"
        ))?
        .query_map([limit], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (library, asset_id, named) in &rows {
        if *named {
            let library = LibraryId::parse(library).map_err(|e| IndexError::Other(e.to_string()))?;
            stamp(conn, &library, ChangeKind::Asset, asset_id)?;
        }
    }
    Ok(rows.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Index, SidecarFile, asset_detail, changes_after, dump, feed_head, put_sidecar};
    use fotela_protocol::sidecar::role;
    use fotela_protocol::{AssetId, BlobEntry, ContentHash, Exif, Gps, Locator, Sidecar, SidecarKey, Timestamp};

    fn lib() -> LibraryId {
        LibraryId::from_u128(7)
    }

    fn id(n: u8) -> String {
        AssetId::from_u128(u128::from(n)).to_string()
    }

    fn put(conn: &Connection, n: u8, gps: Option<(f64, f64)>) {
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
            exif: Exif {
                gps: gps.map(|(lat, lon)| Gps { lat, lon, alt: None }),
                ..Default::default()
            },
            sources: Vec::new(),
            extra: Default::default(),
        };
        let key = SidecarKey::from_raw(format!("{n}.json"));
        put_sidecar(conn, &lib(), &key, &SidecarFile::Asset(Box::new(sidecar))).unwrap();
    }

    /// Photos 1 and 2 with a position, 3 without.
    fn index() -> Index {
        let ix = Index::create_in_memory().unwrap();
        ix.conn()
            .execute(
                "INSERT INTO library (library_id, slug, name) VALUES (?1, 'family', 'family')",
                [lib().as_str()],
            )
            .unwrap();
        put(ix.conn(), 1, Some((50.62, 10.2)));
        put(ix.conn(), 2, Some((0.0, 0.0)));
        put(ix.conn(), 3, None);
        ix
    }

    fn placed(file: &str, town: Option<i64>) -> Placed {
        Placed {
            file: file.into(),
            town,
            region: None,
            country: town.map(|_| 1),
        }
    }

    /// Looks everything up in `file`: photo 1 is in a town, the others nowhere.
    fn look_up(conn: &Connection, file: &str) {
        let found: Vec<_> = positions_to_look(conn, Looked::Places, file, "", 100)
            .unwrap()
            .into_iter()
            .map(|at| {
                let town = (at.lat > 1.0).then_some(3);
                (at, placed(file, town))
            })
            .collect();
        put_places(conn, &found).unwrap();
    }

    fn place(conn: &Connection, n: u8) -> Option<Placed> {
        asset_detail(conn, &lib(), &id(n)).unwrap().unwrap().place
    }

    fn stamped(conn: &Connection, f: impl FnOnce()) -> Vec<String> {
        let before = feed_head(conn, &lib()).unwrap();
        f();
        let changes = changes_after(conn, &lib(), before, 100).unwrap();
        changes.into_iter().map(|c| c.id).collect()
    }

    #[test]
    fn a_name_that_comes_changes_or_goes_stamps_its_photo_and_no_name_stamps_nothing() {
        let ix = index();
        let c = ix.conn();
        assert_eq!(positions_to_look_count(c, Looked::Places, "f1").unwrap(), 2);
        assert_eq!(stamped(c, || look_up(c, "f1")), [id(1)], "it comes");
        assert_eq!(
            positions_to_look_count(c, Looked::Places, "f1").unwrap(),
            0,
            "nowhere is an answer too"
        );
        assert_eq!(place(c, 1), Some(placed("f1", Some(3))));
        assert_eq!(place(c, 2), Some(placed("f1", None)));
        assert_eq!(place(c, 3), None);
        assert_eq!(positions_to_look_count(c, Looked::Places, "f2").unwrap(), 2, "a new file");
        assert_eq!(stamped(c, || look_up(c, "f2")), [id(1)], "it changes");
        assert_eq!(
            stamped(c, || assert_eq!(clear_looked(c, Looked::Places, 1).unwrap(), 1)),
            [id(1)],
            "it goes"
        );
        assert_eq!(
            stamped(c, || assert_eq!(clear_looked(c, Looked::Places, 9).unwrap(), 1)),
            Vec::<String>::new()
        );
        assert_eq!(clear_looked(c, Looked::Places, 9).unwrap(), 0);
        assert_eq!(place(c, 1), None);
    }

    #[test]
    fn a_changed_position_makes_its_name_stale() {
        let ix = index();
        let c = ix.conn();
        look_up(c, "f1");
        put(c, 1, Some((0.5, 0.5)));
        assert_eq!(place(c, 1), None, "the old place is not shown for the new position");
        let next = positions_to_look(c, Looked::Places, "f1", "", 100).unwrap();
        assert_eq!(next.iter().map(|p| p.asset_id.clone()).collect::<Vec<_>>(), [id(1)]);
        assert_eq!(
            stamped(c, || look_up(c, "f1")),
            [id(1)],
            "a client that had the old name is told"
        );
        put(c, 1, None);
        assert_eq!(place(c, 1), None);
        assert_eq!(positions_to_look_count(c, Looked::Places, "f1").unwrap(), 0);
    }

    #[test]
    fn what_was_found_for_a_position_the_photo_no_longer_has_is_not_stored() {
        let ix = index();
        let c = ix.conn();
        let found = positions_to_look(c, Looked::Places, "f1", "", 1).unwrap();
        put(c, 1, Some((0.5, 0.5)));
        let late: Vec<_> = found.into_iter().map(|at| (at, placed("f1", Some(3)))).collect();
        assert_eq!(stamped(c, || put_places(c, &late).unwrap()), Vec::<String>::new());
        assert_eq!(positions_to_look_count(c, Looked::Places, "f1").unwrap(), 2);
    }

    #[test]
    fn positions_are_listed_in_pages() {
        let ix = index();
        let c = ix.conn();
        let first = positions_to_look(c, Looked::Places, "f1", "", 1).unwrap();
        assert_eq!(first[0].asset_id, id(1));
        assert_eq!(
            positions_to_look(c, Looked::Places, "f1", &first[0].asset_id, 9).unwrap()[0].asset_id,
            id(2)
        );
    }

    #[test]
    fn places_are_not_in_the_canonical_dump() {
        let ix = index();
        let before = dump(ix.conn()).unwrap();
        look_up(ix.conn(), "f1");
        assert_eq!(dump(ix.conn()).unwrap(), before);
    }

    #[test]
    fn a_landmark_comes_changes_and_goes_without_the_towns_being_looked_up_again() {
        let ix = index();
        let c = ix.conn();
        look_up(c, "f1");
        let look = |file: &str, landmark: Option<i64>| {
            let found: Vec<_> = positions_to_look(c, Looked::Landmarks, file, "", 100)
                .unwrap()
                .into_iter()
                .map(|at| {
                    let here = at.lat > 1.0;
                    let marked = Marked {
                        file: file.into(),
                        landmark: landmark.filter(|_| here),
                        sight: here.then_some(8),
                    };
                    (at, marked)
                })
                .collect();
            put_landmarks(c, &found).unwrap();
        };
        let landmark = |n: u8| asset_detail(c, &lib(), &id(n)).unwrap().unwrap().landmark;
        assert_eq!(positions_to_look_count(c, Looked::Landmarks, "m1").unwrap(), 2);
        assert_eq!(stamped(c, || look("m1", Some(5))), [id(1)], "it comes");
        assert_eq!(stamped(c, || look("m2", None)), [id(1)], "it changes");
        let found = landmark(1).unwrap();
        assert_eq!((found.file.as_str(), found.landmark, found.sight), ("m2", None, Some(8)));
        assert_eq!(positions_to_look_count(c, Looked::Places, "f1").unwrap(), 0, "the towns stay");
        put(c, 1, Some((0.5, 0.5)));
        assert_eq!(landmark(1), None, "the old landmark is not shown for the new position");
        put(c, 1, Some((50.62, 10.2)));
        assert!(has_looked(c, Looked::Landmarks).unwrap());
        assert_eq!(
            stamped(c, || assert_eq!(clear_looked(c, Looked::Landmarks, 9).unwrap(), 2)),
            [id(1)],
            "it goes"
        );
        assert_eq!((landmark(1), place(c, 1)), (None, Some(placed("f1", Some(3)))));
        assert!(!has_looked(c, Looked::Landmarks).unwrap());
    }
}

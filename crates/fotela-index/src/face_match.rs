//! The faces fotela matched to a named person by itself (docs/architecture/faces.md): which
//! person, and how similar. A cache outside the canonical dump, filled in by the faces worker
//! after the photos are there, and never what a person said: that is `face_decision`. What is
//! stored counts only while no decision says otherwise (the view `face_person`), so a decision
//! counts at once, before the worker has compared the faces again.

use crate::query::face_ref;
use crate::{Result, TimelineRow};
use fotela_protocol::LibraryId;
use fotela_protocol::journal::{FaceBox, FaceRef};
use rusqlite::{Connection, params};
use std::collections::HashMap;

/// A face matched to a person. `similarity` is in millionths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaceMatch {
    pub face: FaceRef,
    pub person_id: String,
    pub similarity: u32,
}

/// One face of a person on a photo: named by someone, or matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct PersonFace {
    #[serde(rename = "box")]
    pub face_box: FaceBox,
    /// Somebody said it is them.
    pub named: bool,
}

/// Where a page of a person's photos, the least sure first, ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsureCursor {
    pub rank: i64,
    pub asset_id: String,
}

/// Every match stored for the library, also those a decision contradicts, by face.
pub fn face_matches(conn: &Connection, lib: &LibraryId) -> Result<Vec<FaceMatch>> {
    let mut stmt = conn.prepare_cached(
        "SELECT asset_id, x, y, w, h, person_id, similarity FROM face_match WHERE library_id = ?1
         ORDER BY asset_id, x, y, w, h",
    )?;
    let mut rows = stmt.query([lib.as_str()])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(FaceMatch {
            face: face_ref(r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?])?,
            person_id: r.get(5)?,
            similarity: r.get(6)?,
        });
    }
    Ok(out)
}

/// Whether any match is stored for the library.
pub fn has_face_matches(conn: &Connection, lib: &LibraryId) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM face_match WHERE library_id = ?1 LIMIT 1")?
        .exists([lib.as_str()])?)
}

/// Removes the matches of the faces `gone` and stores `found`, each in place of what was stored for
/// its face. One of a photo or a person that went meanwhile is left out. In one transaction of the
/// caller's.
pub fn put_face_matches(conn: &Connection, lib: &LibraryId, gone: &[FaceRef], found: &[FaceMatch]) -> Result<()> {
    for face in gone {
        let [x, y, w, h] = <[u16; 4]>::from(face.face_box);
        conn.prepare_cached("DELETE FROM face_match WHERE asset_id = ?1 AND x = ?2 AND y = ?3 AND w = ?4 AND h = ?5")?
            .execute(params![face.asset, x, y, w, h])?;
    }
    for m in found {
        let [x, y, w, h] = <[u16; 4]>::from(m.face.face_box);
        conn.prepare_cached(
            "INSERT OR REPLACE INTO face_match (asset_id, x, y, w, h, library_id, person_id, similarity)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8
             WHERE EXISTS (SELECT 1 FROM asset WHERE asset_id = ?1 AND library_id = ?6)
               AND EXISTS (SELECT 1 FROM person WHERE person_id = ?7 AND library_id = ?6)",
        )?
        .execute(params![m.face.asset, x, y, w, h, lib.as_str(), m.person_id, m.similarity])?;
    }
    Ok(())
}

/// Removes every match stored for the library.
pub fn clear_face_matches(conn: &Connection, lib: &LibraryId) -> Result<usize> {
    Ok(conn
        .prepare_cached("DELETE FROM face_match WHERE library_id = ?1")?
        .execute([lib.as_str()])?)
}

/// The matches on one photo that no decision contradicts: each face and its person.
pub fn matched_on(conn: &Connection, asset_id: &str) -> Result<Vec<(FaceBox, String)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT asset_id, x, y, w, h, person_id FROM face_person WHERE asset_id = ?1 AND named = 0 ORDER BY x, y, w, h",
    )?;
    let mut rows = stmt.query([asset_id])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let face = face_ref(r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?])?;
        out.push((face.face_box, r.get(5)?));
    }
    Ok(out)
}

/// The person's faces on each of these photos, by photo; a merged person's id stands for the one
/// they were merged into.
pub fn person_faces_on(conn: &Connection, person_id: &str, asset_ids: &[String]) -> Result<HashMap<String, Vec<PersonFace>>> {
    let mut stmt = conn.prepare_cached(
        "SELECT asset_id, x, y, w, h, named FROM face_person
         WHERE asset_id = ?1 AND person_id = coalesce((SELECT to_id FROM person_alias WHERE from_id = ?2), ?2)
         ORDER BY x, y, w, h",
    )?;
    let mut out = HashMap::new();
    for id in asset_ids {
        let mut rows = stmt.query(params![id, person_id])?;
        let mut faces = Vec::new();
        while let Some(r) = rows.next()? {
            let face = face_ref(r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?])?;
            faces.push(PersonFace {
                face_box: face.face_box,
                named: r.get(5)?,
            });
        }
        out.insert(id.clone(), faces);
    }
    Ok(out)
}

/// One page of a person's photos, those matched with the least similarity first and those somebody
/// named last, without trashed photos; with each where a page that ends with it goes on.
pub fn person_unsure_first(
    conn: &Connection,
    lib: &LibraryId,
    person_id: &str,
    after: Option<&UnsureCursor>,
    limit: u32,
) -> Result<Vec<(TimelineRow, UnsureCursor)>> {
    let (rank, id) = after.map_or((-1, ""), |c| (c.rank, c.asset_id.as_str()));
    crate::query::person_by_rank(conn, lib, person_id, rank, id, limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Collection, Index, collection_ids, person_covers, persons};
    use fotela_protocol::ContentHash;

    fn lib() -> LibraryId {
        LibraryId::from_u128(7)
    }

    fn bx(x: u16) -> FaceBox {
        FaceBox::new(x, 0, 1000, 1000).unwrap()
    }

    fn face(asset: &str, x: u16) -> FaceRef {
        FaceRef {
            asset: asset.into(),
            face_box: bx(x),
        }
    }

    fn matched(asset: &str, x: u16, person: &str, similarity: u32) -> FaceMatch {
        FaceMatch {
            face: face(asset, x),
            person_id: person.into(),
            similarity,
        }
    }

    /// Photos A to E and the people MUM and DAD; A is named MUM.
    fn world() -> Index {
        let ix = Index::create_in_memory().unwrap();
        let c = ix.conn();
        let l = lib();
        c.execute(
            "INSERT INTO library (library_id, slug, name) VALUES (?1, 'family', 'Family')",
            [l.as_str()],
        )
        .unwrap();
        for (i, id) in ["A", "B", "C", "D", "E"].into_iter().enumerate() {
            c.execute(
                "INSERT INTO asset (asset_id, library_id, sidecar_key, imported_at, sort_ts, captured_local)
                 VALUES (?1, ?2, ?1 || '.json', '2026-01-01T00:00:00Z', ?3, '2020-01-0' || (?3 + 1) || 'T00:00:00')",
                params![id, l.as_str(), i as i64],
            )
            .unwrap();
            c.execute(
                "INSERT INTO blob (library_id, content_hash, asset_id, role, locator, size, mime)
                 VALUES (?1, ?2, ?3, 'primary', 'p:' || ?3, 10, 'image/jpeg')",
                params![l.as_str(), ContentHash::from_bytes(&[i as u8; 32]).as_str(), id],
            )
            .unwrap();
        }
        for p in ["MUM", "DAD"] {
            c.execute(
                "INSERT INTO person (person_id, library_id, name, changed_at, changed_by) VALUES (?1, ?2, ?1, 't', 'a')",
                params![p, l.as_str()],
            )
            .unwrap();
        }
        decide(c, "A", 0, "MUM", "assign");
        ix
    }

    fn decide(c: &Connection, asset: &str, x: i64, person: &str, verdict: &str) {
        c.execute(
            "INSERT INTO face_decision (asset_id, x, y, w, h, person_id, verdict) VALUES (?1, ?2, 0, 1000, 1000, ?3, ?4)",
            params![asset, x, person, verdict],
        )
        .unwrap();
    }

    fn photos(c: &Connection, person: &str) -> Vec<String> {
        let mut ids = collection_ids(c, &lib(), &Collection::Person(person.into())).unwrap();
        ids.sort();
        ids
    }

    #[test]
    fn a_match_counts_until_a_decision_contradicts_it() {
        let ix = world();
        let c = ix.conn();
        let found = ["B", "C", "D", "E"].map(|a| matched(a, 0, "MUM", 600_000));
        put_face_matches(c, &lib(), &[], &found).unwrap();
        assert_eq!(photos(c, "MUM"), ["A", "B", "C", "D", "E"]);
        assert_eq!(persons(c, &lib()).unwrap()[1].faces, 5);

        // Said not to be her; said to be someone else; ignored; another face of the photo is her.
        decide(c, "B", 0, "MUM", "reject");
        decide(c, "C", 0, "DAD", "assign");
        c.execute("INSERT INTO face_ignored VALUES ('D', 0, 0, 1000, 1000)", [])
            .unwrap();
        decide(c, "E", 5000, "MUM", "assign");
        assert_eq!(photos(c, "MUM"), ["A", "E"]);
        assert_eq!(photos(c, "DAD"), ["C"]);
        assert_eq!(matched_on(c, "E").unwrap(), []);
        let on = person_faces_on(c, "MUM", &["A".into(), "B".into(), "E".into()]).unwrap();
        assert_eq!(
            (on["A"].as_slice(), on["B"].len(), on["E"].as_slice()),
            (
                [PersonFace {
                    face_box: bx(0),
                    named: true
                }]
                .as_slice(),
                0,
                [PersonFace {
                    face_box: bx(5000),
                    named: true
                }]
                .as_slice()
            )
        );
        // Taken back: the match counts again.
        c.execute("DELETE FROM face_decision WHERE asset_id = 'B'", []).unwrap();
        assert_eq!(photos(c, "MUM"), ["A", "B", "E"]);
        c.execute("INSERT INTO face_skipped VALUES ('B', 0, 0, 1000, 1000)", [])
            .unwrap();
        assert_eq!(photos(c, "MUM"), ["A", "E"]);
    }

    /// What the proposal compares faces with is read from the decisions: a match never brings in the next.
    #[test]
    fn a_match_is_never_a_reference() {
        let ix = world();
        let c = ix.conn();
        let all = ["A", "B", "C"].map(String::from);
        let before = (
            crate::face_decisions(c, &lib()).unwrap(),
            crate::face_decisions_on(c, &lib(), &all).unwrap(),
        );
        put_face_matches(c, &lib(), &[], &[matched("B", 0, "MUM", 900_000)]).unwrap();
        assert_eq!(photos(c, "MUM"), ["A", "B"]);
        let after = (
            crate::face_decisions(c, &lib()).unwrap(),
            crate::face_decisions_on(c, &lib(), &all).unwrap(),
        );
        assert_eq!(after, before);
    }

    #[test]
    fn a_cover_is_a_named_face() {
        let ix = world();
        let c = ix.conn();
        put_face_matches(
            c,
            &lib(),
            &[],
            &[matched("B", 0, "MUM", 900_000), matched("C", 0, "DAD", 900_000)],
        )
        .unwrap();
        let covers = person_covers(c, &lib()).unwrap();
        assert_eq!(covers, [("MUM".to_owned(), face("A", 0))]);
    }

    #[test]
    fn a_persons_photos_come_the_least_sure_first_and_the_named_last_over_any_pages() {
        let ix = world();
        let c = ix.conn();
        let found = [
            matched("B", 0, "MUM", 900_000),
            matched("C", 0, "MUM", 510_000),
            matched("D", 0, "MUM", 700_000),
            matched("E", 0, "MUM", 510_000),
        ];
        put_face_matches(c, &lib(), &[], &found).unwrap();
        let (mut seen, mut after) = (Vec::new(), None);
        loop {
            let page = person_unsure_first(c, &lib(), "MUM", after.as_ref(), 2).unwrap();
            let Some((_, last)) = page.last() else { break };
            after = Some(last.clone());
            seen.extend(page.into_iter().map(|(row, _)| row.asset_id));
        }
        assert_eq!(seen, ["C", "E", "D", "B", "A"]);
    }

    #[test]
    fn what_is_stored_follows_the_photo_and_the_person() {
        let ix = world();
        let c = ix.conn();
        put_face_matches(
            c,
            &lib(),
            &[],
            &[
                matched("B", 0, "MUM", 600_000),
                matched("GONE", 0, "MUM", 600_000),
                matched("C", 0, "NOBODY", 600_000),
            ],
        )
        .unwrap();
        assert_eq!(face_matches(c, &lib()).unwrap(), [matched("B", 0, "MUM", 600_000)]);
        // Of another person now, and then of nobody.
        put_face_matches(c, &lib(), &[], &[matched("B", 0, "DAD", 650_000)]).unwrap();
        assert_eq!(
            (photos(c, "MUM"), photos(c, "DAD")),
            (vec!["A".to_owned()], vec!["B".to_owned()])
        );
        put_face_matches(c, &lib(), &[face("B", 0)], &[]).unwrap();
        assert!(!has_face_matches(c, &lib()).unwrap());
    }
}

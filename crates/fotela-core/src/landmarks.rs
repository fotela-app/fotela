//! Which landmark and which sight a position is at, as the landmark file says
//! (docs/architecture/place-names.md). The file is a published SQLite database beside the border
//! file; `scripts/places/landmarks.py` writes it, and its class `Landmarks` is the reference for
//! every comparison here.

use crate::places::{KM_PER_DEGREE, PlaceName, about, holds, km_away, opened, unpack, unusable};
use fotela_index::Marked;
use fotela_store::PlacesFile;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

const FORMAT: i64 = 1;
const KIND: &str = "landmarks";
/// A landmark that does not hold the point counts this near (metres), when so many languages name it.
const BESIDE_M: f64 = 50.0;
const BESIDE_LANGUAGES: i64 = 5;
/// At this distance (metres) one would weigh nothing.
const NOTHING_M: f64 = 60.0;
/// A landmark so many languages name comes before the smallest area that holds the point.
const KNOWN_LANGUAGES: f64 = 2.0;
const SIGHT_M: f64 = 30.0;
/// Sights are numbered by squares of 1/SQUARE degree, IN_A_SQUARE numbers to each.
const SQUARE: f64 = 100.0;
const IN_A_SQUARE: i64 = 4096;
const SIGHT_SCALE: f64 = 100_000.0;

/// The file this build knows, for `serve` to download when an administrator asks.
pub fn known() -> PlacesFile {
    PlacesFile {
        id: "landmarks-2026-12-16.1".to_owned(),
        url: "https://github.com/fotela-app/fotela/releases/download/landmarks-2026-12-16.1/landmarks-2026-12-16.1.db.gz"
            .to_owned(),
        size: 294_802_198,
        sha256: "53924e37f762dfbd4ae5edf70c84446de4e9320531bfaf19efe65efc70dd63b5".to_owned(),
        unpacked: 521_576_448,
    }
}

/// An open landmark file.
pub struct Landmarks {
    id: String,
    release: String,
    db: Mutex<Connection>,
}

/// The path is never shown.
impl std::fmt::Debug for Landmarks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Landmarks").field("id", &self.id).finish_non_exhaustive()
    }
}

/// Column and row of the square a position is in, from the south-west.
fn square(lat: f64, lon: f64) -> (i64, i64) {
    (
        ((lon + 180.0) * SQUARE).floor() as i64,
        ((lat + 90.0) * SQUARE).floor() as i64,
    )
}

/// Degrees of latitude and of longitude that reach `metres` from a position.
fn reach(lat: f64, metres: f64) -> (f64, f64) {
    let dy = metres / 1000.0 / KM_PER_DEGREE;
    (dy, dy / lat.to_radians().cos().max(0.01))
}

fn landmark(db: &Connection, lat: f64, lon: f64) -> rusqlite::Result<Option<i64>> {
    let (dy, dx) = reach(lat, BESIDE_M);
    let mut stmt = db.prepare_cached(
        "SELECT l.id, l.languages, l.km2, l.scale, l.outline FROM box b JOIN landmark l ON l.id = b.id
         WHERE b.x0 <= ?1 AND b.x1 >= ?2 AND b.y0 <= ?3 AND b.y1 >= ?4",
    )?;
    let mut rows = stmt.query(params![lon + dx, lon - dx, lat + dy, lat - dy])?;
    // The best known, then the smallest; and the smallest of those that hold the point.
    let mut known: Option<(f64, f64, i64)> = None;
    let mut held: Option<(f64, i64)> = None;
    while let Some(r) = rows.next()? {
        let (id, languages, km2): (i64, i64, Option<f64>) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let mut rings = unpack(r.get_ref(4)?.as_blob()?, r.get::<_, i64>(3)? as f64)?;
        // A single point is a side of no length, so that it has a distance.
        for ring in rings.iter_mut().filter(|ring| ring.len() == 1) {
            ring.push(ring[0]);
        }
        let size = km2.unwrap_or(f64::INFINITY);
        let weight = if km2.is_some() && holds(&rings, lon, lat) {
            if held.is_none_or(|(s, i)| (size, id) < (s, i)) {
                held = Some((size, id));
            }
            languages as f64
        } else if languages >= BESIDE_LANGUAGES {
            let m = km_away(&rings, lon, lat) * 1000.0;
            if m > BESIDE_M {
                continue;
            }
            languages as f64 * (1.0 - m / NOTHING_M)
        } else {
            continue;
        };
        if weight >= KNOWN_LANGUAGES && known.is_none_or(|(w, s, i)| (-weight, size, id) < (-w, s, i)) {
            known = Some((weight, size, id));
        }
    }
    Ok(known.map(|(_, _, id)| id).or(held.map(|(_, id)| id)))
}

fn sight(db: &Connection, lat: f64, lon: f64) -> rusqlite::Result<Option<i64>> {
    let (dy, dx) = reach(lat, SIGHT_M);
    let ((x0, y0), (x1, y1)) = (square(lat - dy, lon - dx), square(lat + dy, lon + dx));
    let mut stmt = db.prepare_cached("SELECT id, x, y FROM sight WHERE id BETWEEN ?1 AND ?2")?;
    let mut best: Option<(f64, i64)> = None;
    for row in y0..=y1 {
        // The squares of one row are numbered one after another.
        let first = |column: i64| (row * 360 * SQUARE as i64 + column) * IN_A_SQUARE;
        let mut rows = stmt.query([first(x0), first(x1) + IN_A_SQUARE - 1])?;
        while let Some(r) = rows.next()? {
            let (id, x, y): (i64, f64, f64) = (r.get(0)?, r.get::<_, i64>(1)? as f64, r.get::<_, i64>(2)? as f64);
            let at = (x / SIGHT_SCALE, y / SIGHT_SCALE);
            let m = km_away(&vec![vec![at, at]], lon, lat) * 1000.0;
            if m <= SIGHT_M && best.is_none_or(|b| (m, id) < b) {
                best = Some((m, id));
            }
        }
    }
    Ok(best.map(|(_, id)| id))
}

impl Landmarks {
    /// Opens the file read-only. The error says why it cannot be used, without its path.
    pub fn open(path: &Path) -> std::result::Result<Landmarks, String> {
        let db = opened(path, FORMAT)?;
        // A border file has the same format number and no kind.
        let kind: Option<String> = db
            .query_row("SELECT value FROM about WHERE key = 'kind'", [], |r| r.get(0))
            .optional()
            .map_err(unusable)?;
        if kind.as_deref() != Some(KIND) {
            return Err("it is of another format".to_owned());
        }
        let (id, release) = (about(&db, "id")?, about(&db, "release")?);
        for probe in [
            "SELECT id, languages, km2, scale, name, en, zh, outline FROM landmark LIMIT 1",
            "SELECT id, x0, x1, y0, y1 FROM box LIMIT 1",
            "SELECT id, x, y, name, en, zh FROM sight LIMIT 1",
        ] {
            db.query_row(probe, [], |_| Ok(())).map_err(unusable)?;
        }
        Ok(Landmarks {
            id,
            release,
            db: Mutex::new(db),
        })
    }

    /// `about.id`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// `about.release`.
    pub fn release(&self) -> &str {
        &self.release
    }

    /// For one lookup.
    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The landmark a position is in or beside, and the nearest sight, each `None` when there is none.
    pub fn find(&self, lat: f64, lon: f64) -> rusqlite::Result<Marked> {
        let mut found = Marked {
            file: self.id.clone(),
            landmark: None,
            sight: None,
        };
        // Neither is true of a number that is not finite.
        if (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) {
            let db = self.db();
            found.landmark = landmark(&db, lat, lon)?;
            found.sight = sight(&db, lat, lon)?;
        }
        Ok(found)
    }

    /// The names of the landmark and the sight. None of either when `marked.file` is not this file.
    pub fn names(&self, marked: &Marked) -> rusqlite::Result<(Option<PlaceName>, Option<PlaceName>)> {
        if marked.file != self.id {
            return Ok((None, None));
        }
        let db = self.db();
        let name = |sql: &str, key: Option<i64>| -> rusqlite::Result<Option<PlaceName>> {
            let Some(key) = key else {
                return Ok(None);
            };
            db.prepare_cached(sql)?.query_row([key], PlaceName::of_row).optional()
        };
        Ok((
            name("SELECT name, en, zh FROM landmark WHERE id = ?1", marked.landmark)?,
            name("SELECT name, en, zh FROM sight WHERE id = ?1", marked.sight)?,
        ))
    }
}

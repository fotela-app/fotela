//! Where a position is, as the border file says (docs/architecture/place-names.md). The file is a
//! published SQLite database of outlines and names; `scripts/places/borders.py` writes it, and its
//! class `Borders` is the reference for every comparison here.

use fotela_index::Placed;
use fotela_store::PlacesFile;
use rusqlite::types::Type;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

const FORMAT: i64 = 1;
/// Outlines are whole numbers of 1/SCALE degree, about 11 m.
const SCALE: f64 = 10_000.0;
pub(crate) const KM_PER_DEGREE: f64 = 111.2;
/// A point in no area at all takes a town this near, one inside a region or a country only this near.
const AWAY_KM: f64 = 1.0;
const INSIDE_KM: f64 = 0.5;
/// The towns no further than this beyond the nearest one are chosen among by rank.
const BESIDE_KM: f64 = 0.1;

/// The file this build knows, for `serve` to download when an administrator asks.
pub fn known() -> PlacesFile {
    PlacesFile {
        id: "2026-12-16.1".to_owned(),
        url: "https://github.com/fotela-app/fotela/releases/download/places-2026-12-16.1/places-2026-12-16.1.db.gz".to_owned(),
        size: 82_247_010,
        sha256: "d17e6986a8cd7cd90334ffe9fe7e428c3a0add6c4a4211de2944fdabb50868f2".to_owned(),
        unpacked: 124_567_552,
    }
}

/// An open border file.
pub struct Borders {
    id: String,
    release: String,
    db: Mutex<Connection>,
    /// Whether a town is looked for near a point of the country.
    shore: HashMap<i64, bool>,
}

/// The path is never shown.
impl std::fmt::Debug for Borders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Borders").field("id", &self.id).finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PlaceName {
    /// The local one.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub en: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zh: Option<String>,
}

impl PlaceName {
    /// Of a row (name, en, zh).
    pub(crate) fn of_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PlaceName> {
        Ok(PlaceName {
            name: r.get(0)?,
            en: r.get(1)?,
            zh: r.get(2)?,
        })
    }

    /// What tells two names apart: the English one where there is one.
    fn called(&self) -> String {
        self.en
            .as_deref()
            .filter(|en| !en.is_empty())
            .unwrap_or(&self.name)
            .to_lowercase()
    }

    /// Everything it is called. A sight is often listed under one name only, in any language.
    fn all(&self) -> impl Iterator<Item = String> {
        [Some(&self.name), self.en.as_ref(), self.zh.as_ref()]
            .into_iter()
            .flatten()
            .filter(|name| !name.is_empty())
            .map(|name| name.to_lowercase())
    }
}

/// From the nearest thing out. Of the town, the region and the country, one that is called as one
/// before it is left out; a landmark called as any of them in any language is left out, and so is a
/// sight called as any of the rest, so that an app that knows neither still has the town.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Place {
    /// A sight within 30 m: the photo was taken near it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub near: Option<PlaceName>,
    /// What it was taken in or at: a park, a campus, a famous building.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub landmark: Option<PlaceName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub town: Option<PlaceName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<PlaceName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<PlaceName>,
}

impl Place {
    /// With the landmark and the sight, those that say something more. `None` when nothing is named.
    pub(crate) fn with(place: Option<Place>, landmark: Option<PlaceName>, near: Option<PlaceName>) -> Option<Place> {
        let mut place = place.unwrap_or_default();
        let mut said: HashSet<String> = [&place.town, &place.region, &place.country]
            .into_iter()
            .flatten()
            .flat_map(PlaceName::all)
            .collect();
        let mut says_more = |n: &PlaceName| {
            let new = n.all().all(|name| !said.contains(&name));
            said.extend(n.all());
            new
        };
        place.landmark = landmark.filter(&mut says_more);
        place.near = near.filter(&mut says_more);
        (place != Place::default()).then_some(place)
    }
}

/// Rings of points (longitude, latitude), each closed.
pub(crate) type Rings = Vec<Vec<(f64, f64)>>;

/// An area as far as choosing needs it, its outline unpacked.
struct Area {
    id: i64,
    country: i64,
    region: Option<i64>,
    rank: Option<i64>,
    rings: Rings,
}

fn damaged() -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, Type::Blob, "an outline is damaged".into())
}

/// The next number of an outline, 7 bits a byte.
fn number(blob: &[u8], at: &mut usize) -> rusqlite::Result<u64> {
    let mut n = 0u64;
    let mut shift = 0u32;
    loop {
        let b = *blob.get(*at).ok_or_else(damaged)?;
        *at += 1;
        // The tenth byte has room for one bit more, and there is no eleventh.
        if shift > 63 || (shift == 63 && b & 126 != 0) {
            return Err(damaged());
        }
        n |= u64::from(b & 127) << shift;
        if b < 128 {
            return Ok(n);
        }
        shift += 7;
    }
}

fn unzigzag(n: u64) -> i64 {
    (n >> 1) as i64 ^ -((n & 1) as i64)
}

/// An outline in whole numbers of 1/`scale` degree.
pub(crate) fn unpack(blob: &[u8], scale: f64) -> rusqlite::Result<Rings> {
    let mut rings = Vec::new();
    let mut at = 0;
    while at < blob.len() {
        let count = number(blob, &mut at)?;
        // A point is two numbers of at least a byte each: checked before anything is allocated.
        let fits = count.checked_mul(2).is_some_and(|n| n <= (blob.len() - at) as u64);
        if !fits {
            return Err(damaged());
        }
        let (mut x, mut y) = (0i64, 0i64);
        let mut ring = Vec::with_capacity(count as usize);
        for _ in 0..count {
            x = x.wrapping_add(unzigzag(number(blob, &mut at)?));
            y = y.wrapping_add(unzigzag(number(blob, &mut at)?));
            ring.push((x as f64 / scale, y as f64 / scale));
        }
        rings.push(ring);
    }
    Ok(rings)
}

/// The sides of every ring.
fn sides(rings: &Rings) -> impl Iterator<Item = ((f64, f64), (f64, f64))> {
    rings.iter().flat_map(|ring| ring.windows(2).map(|w| (w[0], w[1])))
}

/// Even-odd over all the rings, so a hole is outside and an island in it is inside.
pub(crate) fn holds(rings: &Rings, x: f64, y: f64) -> bool {
    let mut within = false;
    for ((ax, ay), (bx, by)) in sides(rings) {
        if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
            within = !within;
        }
    }
    within
}

/// Summed with compensation, as Python's `sum` does, so that near equals are ordered alike.
fn size(rings: &Rings) -> f64 {
    let (mut sum, mut lost) = (0.0f64, 0.0f64);
    for ((ax, ay), (bx, by)) in sides(rings) {
        let term = (ax * by - bx * ay) / 2.0;
        let next = sum + term;
        lost += if sum.abs() >= term.abs() {
            (sum - next) + term
        } else {
            (term - next) + sum
        };
        sum = next;
    }
    (sum + lost).abs()
}

pub(crate) fn km_away(rings: &Rings, x: f64, y: f64) -> f64 {
    let (kx, ky) = (y.to_radians().cos() * KM_PER_DEGREE, KM_PER_DEGREE);
    let mut best = f64::INFINITY;
    for ((ax, ay), (bx, by)) in sides(rings) {
        let (ax, ay, bx, by) = ((ax - x) * kx, (ay - y) * ky, (bx - x) * kx, (by - y) * ky);
        let (dx, dy) = (bx - ax, by - ay);
        let length = dx * dx + dy * dy;
        let t = if length == 0.0 {
            0.0
        } else {
            (-(ax * dx + ay * dy) / length).clamp(0.0, 1.0)
        };
        best = best.min((ax + t * dx).hypot(ay + t * dy));
    }
    best
}

/// The areas whose box meets the one from `x0` to `x1` and from `y0` to `y1`.
fn areas(db: &Connection, x0: f64, x1: f64, y0: f64, y1: f64) -> rusqlite::Result<Vec<Area>> {
    let mut stmt = db.prepare_cached(
        "SELECT b.id, a.country, a.region, a.rank, a.outline FROM box b JOIN area a ON a.id = b.id
         WHERE b.x0 <= ?1 AND b.x1 >= ?2 AND b.y0 <= ?3 AND b.y1 >= ?4",
    )?;
    let rows = stmt.query_map(params![x1, x0, y1, y0], |r| {
        Ok(Area {
            id: r.get(0)?,
            country: r.get(1)?,
            region: r.get(2)?,
            rank: r.get(3)?,
            rings: unpack(r.get_ref(4)?.as_blob()?, SCALE)?,
        })
    })?;
    rows.collect()
}

/// Why a query on a file that opened failed. SQLite's words for these name no path.
pub(crate) fn unusable(e: rusqlite::Error) -> String {
    format!("it cannot be read: {e}")
}

/// A published file, read-only, when it is of `format`.
pub(crate) fn opened(path: &Path, format: i64) -> std::result::Result<Connection, String> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    // SQLite's own words for this one hold the path.
    let db = Connection::open_with_flags(fotela_index::for_sqlite(path), flags).map_err(|_| "it cannot be opened".to_owned())?;
    let of: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(unusable)?;
    if of != format {
        return Err("it is of another format".to_owned());
    }
    Ok(db)
}

/// What such a file says of itself.
pub(crate) fn about(db: &Connection, key: &str) -> std::result::Result<String, String> {
    db.query_row("SELECT value FROM about WHERE key = ?1", [key], |r| r.get(0))
        .map_err(unusable)
}

impl Borders {
    /// Opens the file read-only. The error says why it cannot be used, without its path.
    pub fn open(path: &Path) -> std::result::Result<Borders, String> {
        let db = opened(path, FORMAT)?;
        let (id, release) = (about(&db, "id")?, about(&db, "release")?);
        for probe in [
            "SELECT id, country, region, rank, name, en, zh, outline FROM area LIMIT 1",
            "SELECT id, x0, x1, y0, y1 FROM box LIMIT 1",
            "SELECT id, shore, name, en, zh FROM country LIMIT 1",
            // May be empty, but has to be there.
            "SELECT count(*) FROM (SELECT id, name, en, zh FROM region LIMIT 1)",
        ] {
            db.query_row(probe, [], |_| Ok(())).map_err(unusable)?;
        }
        let shore = db
            .prepare("SELECT id, shore FROM country")
            .and_then(|mut stmt| {
                stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)))?
                    .collect::<rusqlite::Result<HashMap<i64, bool>>>()
            })
            .map_err(unusable)?;
        Ok(Borders {
            id,
            release,
            db: Mutex::new(db),
            shore,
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

    /// The town's area, the region and the country of a position, each `None` when there is none.
    pub fn find(&self, lat: f64, lon: f64) -> rusqlite::Result<Placed> {
        let placed = |town, region, country| Placed {
            file: self.id.clone(),
            town,
            region,
            country,
        };
        // Neither is true of a number that is not finite.
        if !((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)) {
            return Ok(placed(None, None, None));
        }
        let db = self.db();
        let mut held: Vec<(f64, Area)> = areas(&db, lon, lon, lat, lat)?
            .into_iter()
            .filter(|a| holds(&a.rings, lon, lat))
            .map(|a| (size(&a.rings), a))
            .collect();
        held.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)));
        let mut country = held.first().map(|(_, a)| a.country);
        held.retain(|(_, a)| Some(a.country) == country);
        let mut town = held
            .iter()
            .map(|(_, a)| a)
            .filter(|a| a.rank.is_some())
            .min_by_key(|a| a.rank)
            .map(|a| (a.id, a.region, a.country));
        if town.is_none() && country.is_none_or(|c| self.shore.get(&c).copied().unwrap_or(false)) {
            let reach = if country.is_none() { AWAY_KM } else { INSIDE_KM };
            let dy = reach / KM_PER_DEGREE;
            let dx = dy / lat.to_radians().cos().max(0.01);
            let mut near: Vec<(f64, Area)> = areas(&db, lon - dx, lon + dx, lat - dy, lat + dy)?
                .into_iter()
                .filter(|a| a.rank.is_some() && country.is_none_or(|c| c == a.country))
                .map(|a| (km_away(&a.rings, lon, lat), a))
                .filter(|(km, _)| *km <= reach)
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)));
            if let Some((nearest, first)) = near.first() {
                country = Some(first.country);
                town = near
                    .iter()
                    .filter(|(km, a)| *km <= nearest + BESIDE_KM && a.country == first.country)
                    .map(|(_, a)| a)
                    .min_by_key(|a| a.rank)
                    .map(|a| (a.id, a.region, a.country));
            }
        }
        Ok(match town {
            Some((id, region, _)) => placed(Some(id), region, country),
            None => placed(None, held.iter().find_map(|(_, a)| a.region), country),
        })
    }

    /// The names of what was found. `None` when `placed.file` is not this file, or nothing is named.
    pub fn place(&self, placed: &Placed) -> rusqlite::Result<Option<Place>> {
        if placed.file != self.id {
            return Ok(None);
        }
        let db = self.db();
        let mut said = HashSet::new();
        let mut part = |sql: &str, key: Option<i64>| -> rusqlite::Result<Option<PlaceName>> {
            let Some(key) = key else {
                return Ok(None);
            };
            let name = db.prepare_cached(sql)?.query_row([key], PlaceName::of_row).optional()?;
            Ok(name.filter(|n| said.insert(n.called())))
        };
        let place = Place {
            town: part("SELECT name, en, zh FROM area WHERE id = ?1", placed.town)?,
            region: part("SELECT name, en, zh FROM region WHERE id = ?1", placed.region)?,
            country: part("SELECT name, en, zh FROM country WHERE id = ?1", placed.country)?,
            ..Place::default()
        };
        Ok((place != Place::default()).then_some(place))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(name: &str, en: Option<&str>, zh: Option<&str>) -> PlaceName {
        PlaceName {
            name: name.to_owned(),
            en: en.map(str::to_owned),
            zh: zh.map(str::to_owned),
        }
    }

    #[test]
    fn a_sight_called_as_the_landmark_in_another_language_is_left_out() {
        let taj = || Some(name("ताज महल", Some("Taj Mahal"), Some("泰姬陵")));
        for listed in ["泰姬陵", "ताज महल", "TAJ MAHAL"] {
            let place = Place::with(None, taj(), Some(name(listed, None, None))).unwrap();
            assert_eq!((place.near, place.landmark), (None, taj()), "{listed}");
        }
        let gate = || Some(name("Great Gate", None, None));
        assert_eq!(Place::with(None, taj(), gate()).unwrap().near, gate());
    }
}

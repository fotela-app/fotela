"""The landmark file: how it is laid out, written and read.

A SQLite file of its own beside the border file, `user_version` 1 and `about.kind` "landmarks"
(docs/architecture/place-names.md). `write` makes one; `Landmarks` looks a point up in it the way fotela
does, and is what fotela's own lookup is tested against.
"""
import math
import os
import sqlite3

from borders import KM_PER_DEGREE, holds, km_away, pack
from borders import unpack as unpack_at_borders_scale
from borders import SCALE as BORDERS_SCALE

FORMAT = 1
KIND = "landmarks"
# A landmark that does not hold the point counts this near, and only when named in so many languages.
BESIDE_M, BESIDE_LANGUAGES = 50, 5
# A landmark named in so many languages comes before the smallest area that holds the point.
KNOWN_LANGUAGES = 2
SIGHT_M = 30
# Sights are numbered by squares of 1/100 degree, at most this many in one.
SQUARE = 100
IN_A_SQUARE = 4096
SIGHT_SCALE = 100_000

SCHEMA = """
CREATE TABLE about (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE landmark (id INTEGER PRIMARY KEY, languages INTEGER NOT NULL, km2 REAL, scale INTEGER NOT NULL,
                       name TEXT NOT NULL, en TEXT, zh TEXT, outline BLOB NOT NULL) STRICT;
CREATE VIRTUAL TABLE box USING rtree(id, x0, x1, y0, y1);
CREATE TABLE sight (id INTEGER PRIMARY KEY, x INTEGER NOT NULL, y INTEGER NOT NULL,
                    name TEXT NOT NULL, en TEXT, zh TEXT) STRICT;
"""


def square(lat, lon):
    """Its column and row, from the south-west."""
    return math.floor((lon + 180) * SQUARE), math.floor((lat + 90) * SQUARE)


def first_in(column, row):
    """The number of a square's first sight."""
    return (row * 360 * SQUARE + column) * IN_A_SQUARE


def write(path, about, landmarks, sights, page_size=8192):
    """`landmarks`: (languages, km2, scale, name, en, zh, rings), in the order they are to be stored; `km2`
    is None for a point or a line, whose "rings" are not closed. `sights`: (lat, lon, name, en, zh)."""
    if os.path.exists(path):
        os.remove(path)
    db = sqlite3.connect(path)
    db.execute(f"PRAGMA page_size={page_size}")
    db.executescript(SCHEMA)
    db.execute(f"PRAGMA user_version={FORMAT}")
    db.executemany("INSERT INTO about VALUES (?,?)", sorted({**about, "kind": KIND}.items()))
    for n, (languages, km2, scale, name, en, zh, rings) in enumerate(landmarks, 1):
        db.execute("INSERT INTO landmark VALUES (?,?,?,?,?,?,?,?)", (n, languages, km2, scale, name, en, zh, pack(rings)))
        xs = [x / scale for ring in rings for x, _ in ring]
        ys = [y / scale for ring in rings for _, y in ring]
        db.execute("INSERT INTO box VALUES (?,?,?,?,?)", (n, min(xs), max(xs), min(ys), max(ys)))
    numbered = sorted((first_in(*square(lat, lon)), round(lat * SIGHT_SCALE), round(lon * SIGHT_SCALE), *names) for lat, lon, *names in sights)
    last, n = None, 0
    for first, y, x, name, en, zh in numbered:
        n = n + 1 if first == last else 0
        last = first
        assert n < IN_A_SQUARE, f"more than {IN_A_SQUARE} sights in one square"
        db.execute("INSERT INTO sight VALUES (?,?,?,?,?,?)", (first + n, x, y, name, en, zh))
    db.commit()
    db.execute("VACUUM")
    db.close()


def unpack(blob, scale):
    """Rings in degrees. A single point is a side of no length, so that it has a distance."""
    k = BORDERS_SCALE / scale
    rings = [[(x * k, y * k) for x, y in ring] for ring in unpack_at_borders_scale(blob)] if k != 1 else unpack_at_borders_scale(blob)
    return [ring * 2 if len(ring) == 1 else ring for ring in rings]


class Landmarks:
    def __init__(self, path):
        self.db = sqlite3.connect(f"file:{path}?mode=ro&immutable=1", uri=True)
        assert self.db.execute("PRAGMA user_version").fetchone()[0] == FORMAT
        assert self.db.execute("SELECT value FROM about WHERE key = 'kind'").fetchone()[0] == KIND

    def find(self, lat, lon):
        """(the landmark, the sight), each None when there is none."""
        return self._landmark(lat, lon), self._sight(lat, lon)

    def _landmark(self, lat, lon):
        dy = BESIDE_M / 1000 / KM_PER_DEGREE
        dx = dy / max(math.cos(math.radians(lat)), 0.01)
        known, held = [], []
        for key, languages, km2, scale, blob in self.db.execute(
            "SELECT l.id, l.languages, l.km2, l.scale, l.outline FROM box b JOIN landmark l ON l.id = b.id"
            " WHERE b.x0 <= ? AND b.x1 >= ? AND b.y0 <= ? AND b.y1 >= ?", (lon + dx, lon - dx, lat + dy, lat - dy)):
            rings = unpack(blob, scale)
            size = math.inf if km2 is None else km2
            if km2 is not None and holds(rings, lon, lat):
                held.append((size, key))
                weight = float(languages)
            elif languages >= BESIDE_LANGUAGES and (m := km_away(rings, lon, lat) * 1000) <= BESIDE_M:
                weight = languages * (1 - m / 60)
            else:
                continue
            if weight >= KNOWN_LANGUAGES:
                known.append((-weight, size, key))
        return min(known)[2] if known else min(held)[1] if held else None

    def _sight(self, lat, lon):
        dy = SIGHT_M / 1000 / KM_PER_DEGREE
        dx = dy / max(math.cos(math.radians(lat)), 0.01)
        (x0, y0), (x1, y1) = square(lat - dy, lon - dx), square(lat + dy, lon + dx)
        best = None
        for row in range(y0, y1 + 1):
            for column in range(x0, x1 + 1):
                first = first_in(column, row)
                for key, x, y in self.db.execute("SELECT id, x, y FROM sight WHERE id BETWEEN ? AND ?", (first, first + IN_A_SQUARE - 1)):
                    m = km_away([[(x / SIGHT_SCALE, y / SIGHT_SCALE)] * 2], lon, lat) * 1000
                    if m <= SIGHT_M and (best is None or (m, key) < best):
                        best = m, key
        return best and best[1]

    def names(self, found):
        """(name, en, zh) of each, or None."""
        return [
            None if key is None else self.db.execute(f"SELECT name, en, zh FROM {table} WHERE id = ?", (key,)).fetchone()
            for table, key in zip(("landmark", "sight"), found)
        ]

    def label(self, lat, lon):
        landmark, sight = (n and (n[1] or n[0]) for n in self.names(self.find(lat, lon)))
        if sight and landmark and sight.lower() == landmark.lower():
            sight = None
        return ", ".join(([f"near {sight}"] if sight else []) + ([landmark] if landmark else []))

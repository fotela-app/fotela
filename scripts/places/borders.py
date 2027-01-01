"""The border file: how it is laid out, written and read.

A SQLite file, `user_version` 1 (docs/architecture/place-names.md). `write` makes one; `Borders`
looks a point up in it the way fotela does, and is what fotela's own lookup is tested against.
"""
import math
import os
import sqlite3

FORMAT = 1
# Outlines are whole numbers of 1/SCALE degree, about 11 m.
SCALE = 10_000
KM_PER_DEGREE = 111.2
# A point in no area at all takes a town this near, one inside a region or a country only this near.
AWAY_KM, INSIDE_KM = 1.0, 0.5
# The towns no further than this beyond the nearest one are chosen among by rank.
BESIDE_KM = 0.1

SCHEMA = """
CREATE TABLE about (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE country (id INTEGER PRIMARY KEY, code TEXT NOT NULL, shore INTEGER NOT NULL,
                      name TEXT NOT NULL, en TEXT, zh TEXT) STRICT;
CREATE TABLE region (id INTEGER PRIMARY KEY, name TEXT NOT NULL, en TEXT, zh TEXT) STRICT;
CREATE TABLE area (id INTEGER PRIMARY KEY, country INTEGER NOT NULL, region INTEGER, rank INTEGER,
                   name TEXT NOT NULL, en TEXT, zh TEXT, outline BLOB NOT NULL) STRICT;
CREATE VIRTUAL TABLE box USING rtree(id, x0, x1, y0, y1);
"""


def pack(rings):
    """Rings of whole-number points, each closed: a count, then each point's step from the last, zigzag, 7 bits a byte."""
    out = bytearray()

    def put(n):
        while n > 127:
            out.append(n & 127 | 128)
            n >>= 7
        out.append(n)

    for ring in rings:
        put(len(ring))
        px = py = 0
        for x, y in ring:
            for d in (x - px, y - py):
                put(2 * d if d >= 0 else -2 * d - 1)
            px, py = x, y
    return bytes(out)


def unpack(blob, scale=SCALE):
    numbers, n, shift = [], 0, 0
    for b in blob:
        n |= (b & 127) << shift
        shift += 7
        if b < 128:
            numbers.append(n)
            n = shift = 0
    rings, i = [], 0
    while i < len(numbers):
        count, i = numbers[i], i + 1
        x = y = 0
        ring = []
        for _ in range(count):
            a, b = numbers[i], numbers[i + 1]
            x += (a >> 1) ^ -(a & 1)
            y += (b >> 1) ^ -(b & 1)
            ring.append((x / scale, y / scale))
            i += 2
        rings.append(ring)
    return rings


def write(path, about, countries, regions, areas, page_size=8192):
    """`countries`: (id, code, shore, name, en, zh); `regions`: (id, name, en, zh);
    `areas`: (country, region, rank, name, en, zh, rings), in the order they are to be stored."""
    if os.path.exists(path):
        os.remove(path)
    db = sqlite3.connect(path)
    db.execute(f"PRAGMA page_size={page_size}")
    db.executescript(SCHEMA)
    db.execute(f"PRAGMA user_version={FORMAT}")
    db.executemany("INSERT INTO about VALUES (?,?)", sorted(about.items()))
    db.executemany("INSERT INTO country VALUES (?,?,?,?,?,?)", countries)
    db.executemany("INSERT INTO region VALUES (?,?,?,?)", regions)
    for n, (country, region, rank, name, en, zh, rings) in enumerate(areas, 1):
        db.execute("INSERT INTO area VALUES (?,?,?,?,?,?,?,?)", (n, country, region, rank, name, en, zh, pack(rings)))
        xs = [x / SCALE for ring in rings for x, _ in ring]
        ys = [y / SCALE for ring in rings for _, y in ring]
        db.execute("INSERT INTO box VALUES (?,?,?,?,?)", (n, min(xs), max(xs), min(ys), max(ys)))
    db.commit()
    db.execute("VACUUM")
    db.close()


def holds(rings, x, y):
    """Even-odd over all the rings, so a hole is outside and an island in it is inside."""
    within = False
    for ring in rings:
        for (ax, ay), (bx, by) in zip(ring, ring[1:]):
            if (ay > y) != (by > y) and x < (bx - ax) * (y - ay) / (by - ay) + ax:
                within = not within
    return within


def size(rings):
    return abs(sum((ax * by - bx * ay) / 2 for ring in rings for (ax, ay), (bx, by) in zip(ring, ring[1:])))


def km_away(rings, x, y):
    kx, ky = math.cos(math.radians(y)) * KM_PER_DEGREE, KM_PER_DEGREE
    best = math.inf
    for ring in rings:
        for (ax, ay), (bx, by) in zip(ring, ring[1:]):
            ax, ay, bx, by = (ax - x) * kx, (ay - y) * ky, (bx - x) * kx, (by - y) * ky
            dx, dy = bx - ax, by - ay
            length = dx * dx + dy * dy
            t = 0.0 if length == 0 else min(1.0, max(0.0, -(ax * dx + ay * dy) / length))
            best = min(best, math.hypot(ax + t * dx, ay + t * dy))
    return best


class Borders:
    def __init__(self, path):
        self.db = sqlite3.connect(f"file:{path}?mode=ro&immutable=1", uri=True)
        assert self.db.execute("PRAGMA user_version").fetchone()[0] == FORMAT
        self.shore = dict(self.db.execute("SELECT id, shore FROM country"))
        self.kept = {}

    def _areas(self, x0, x1, y0, y1):
        rows = self.db.execute(
            "SELECT b.id, a.country, a.region, a.rank FROM box b JOIN area a ON a.id = b.id"
            " WHERE b.x0 <= ? AND b.x1 >= ? AND b.y0 <= ? AND b.y1 >= ?", (x1, x0, y1, y0))
        return rows.fetchall()

    def _rings(self, area):
        if area not in self.kept:
            if len(self.kept) > 3000:
                self.kept.clear()
            self.kept[area] = unpack(self.db.execute("SELECT outline FROM area WHERE id = ?", (area,)).fetchone()[0])
        return self.kept[area]

    def find(self, lat, lon):
        """(the town's area, the region, the country), each None when there is none."""
        held = [a for a in self._areas(lon, lon, lat, lat) if holds(self._rings(a[0]), lon, lat)]
        held.sort(key=lambda a: (size(self._rings(a[0])), a[0]))
        country = held[0][1] if held else None
        held = [a for a in held if a[1] == country]
        towns = [a for a in held if a[3] is not None]
        if not towns and (country is None or self.shore[country]):
            reach = AWAY_KM if country is None else INSIDE_KM
            dy = reach / KM_PER_DEGREE
            dx = dy / max(math.cos(math.radians(lat)), 0.01)
            near = [(km_away(self._rings(a[0]), lon, lat), a) for a in self._areas(lon - dx, lon + dx, lat - dy, lat + dy)
                    if a[3] is not None and country in (None, a[1])]
            near = sorted((n for n in near if n[0] <= reach), key=lambda n: (n[0], n[1][0]))
            if near:
                country = near[0][1][1]
                towns = [a for km, a in near if km <= near[0][0] + BESIDE_KM and a[1] == country]
        if towns:
            town = min(towns, key=lambda a: a[3])
            return town[0], town[2], country
        return None, next((a[2] for a in held if a[2] is not None), None), country

    def names(self, found):
        """The parts to show, from the town out: (name, en, zh). One called as a part before it is left out."""
        parts, said = [], set()
        for table, key in zip(("area", "region", "country"), found):
            if key is None:
                continue
            name, en, zh = self.db.execute(f"SELECT name, en, zh FROM {table} WHERE id = ?", (key,)).fetchone()
            if (en or name).lower() not in said:
                said.add((en or name).lower())
                parts.append((name, en, zh))
        return parts

    def label(self, lat, lon):
        return ", ".join(en or name for name, en, _ in self.names(self.find(lat, lon)))

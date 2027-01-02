"""The landmark file from an extract of Overture (fetch_landmarks.py): build_landmarks.py <folder> <release> <id> <out>.
Writes <out> and <out>.gz; the same extract and the same corrections give the same bytes."""
import glob
import gzip
import hashlib
import math
import os
import shutil
import sys
from concurrent.futures import ProcessPoolExecutor

import duckdb
import numpy as np
import shapely

import borders
import landmarks
import rule

folder, release, file_id, out = sys.argv[1:] if __name__ == "__main__" else [""] * 4
HERE = os.path.dirname(os.path.abspath(__file__))
CORRECTIONS = os.path.join(HERE, "corrections.tsv")
# Above this an area says no more than the region does; a national park is still the name of the trip.
LARGEST_KM2, LARGEST_PARK_KM2 = 2_000, 25_000
# Whose outlines may be in it, all under ODbL or in the public domain: Overture has buildings under other licences too.
SOURCES = {"OpenStreetMap", "Microsoft ML Buildings", "USGS Lidar"}
# Degrees: about 11 m for large areas, 2 m for small ones and buildings, and for what is a point or a line.
# A photo is often taken a few metres inside a small park or beach, which the rough outline cuts off.
ROUGH, FINE = (borders.SCALE, 0.0001), (100_000, 0.00002)
SMALL_KM2 = 1


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        while block := f.read(1 << 20):
            digest.update(block)
    return digest.hexdigest()


def parts(g):
    return [p for part in g.geoms for p in parts(part)] if hasattr(g, "geoms") else [g]


def outline(g, scale, tolerance):
    """Its rings in whole numbers, or for what has no area its points and lines. None when nothing is left."""
    polygons = [p for p in parts(g) if p.geom_type == "Polygon"]
    whole = lambda line: [tuple(c) for c in np.round(shapely.get_coordinates(line) * scale).astype(np.int64).tolist()]
    if not polygons:
        return [line for p in parts(g) if (line := whole(p))] or None
    for t in (tolerance, 0):
        rings = [whole(ring) for p in polygons for ring in shapely.get_rings(shapely.simplify(p, t) if t else p)]
        rings = [ring for ring in rings if len(set(ring)) > 2]
        if rings:
            return rings
    return None


def km2(g, scale):
    lat = (g.bounds[1] + g.bounds[3]) / 2
    return float(f"{g.area * borders.KM_PER_DEGREE ** 2 * math.cos(math.radians(lat)):.6g}")


def one_file(path):
    """The landmarks of one file of the extract: (strip, key, row of landmarks.write)."""
    part = os.path.basename(path).rsplit("-", 1)[0]
    found = []
    rows = duckdb.sql(f"SELECT id, subtype, class, name, en, zh, languages, sources, outline FROM read_parquet('{path}') ORDER BY id").fetchall()
    for key, _, cls, name, en, zh, languages, sources, blob in rows:
        if key in DROPPED or not set(sources) <= SOURCES:
            continue
        g = shapely.make_valid(shapely.from_wkb(bytes(blob)))
        if g.is_empty:
            continue
        # Of a shape with an area only that counts, whatever else is in it.
        size = km2(g, 1) if g.area > 0 else None
        if size is None and languages < landmarks.BESIDE_LANGUAGES:
            continue
        if size is not None and size > (LARGEST_PARK_KM2 if cls == "national_park" else LARGEST_KM2):
            continue
        scale, tolerance = FINE if part == "building" or size is None or size < SMALL_KM2 else ROUGH
        rings = outline(g, scale, tolerance)
        if rings is None and scale != FINE[0]:
            scale, tolerance = FINE
            rings = outline(g, scale, tolerance)
        if rings is None:
            continue
        name, en, zh = RENAMED.get(key) or rule.spelled(name, en, zh)
        x, y = g.bounds[0], g.bounds[1]
        found.append(((int((y + 90) // 2), int((x + 180) // 2), key), (languages, size, scale, name, en if en != name else None, zh if zh != name else None, rings)))
    return found


def read_corrections(path):
    """What is added, renamed and dropped, in the order of the file."""
    added, renamed_, dropped = [], {}, set()
    with open(path, encoding="utf-8") as lines:
        for line in lines:
            if line.startswith("#") or not line.strip():
                continue
            what, *rest = line.rstrip("\n").split("\t")
            if what == "add":
                name, en, zh, lat, lon, radius = rest
                added.append((name, en or None, zh or None, float(lat), float(lon), float(radius)))
            elif what == "name":
                key, name, en, zh = rest
                renamed_[key] = name, en or None, zh or None
            elif what == "drop":
                dropped.add(rest[0])
            else:
                raise SystemExit(f"{path}: not a correction: {what}")
    return added, renamed_, dropped


ADDED, RENAMED, DROPPED = read_corrections(CORRECTIONS)


def circle(lat, lon, metres):
    """A ring of 24 sides."""
    dy = metres / 1000 / borders.KM_PER_DEGREE
    dx = dy / math.cos(math.radians(lat))
    turns = [2 * math.pi * (n % 24) / 24 for n in range(25)]
    return [(round((lon + dx * math.cos(a)) * borders.SCALE), round((lat + dy * math.sin(a)) * borders.SCALE)) for a in turns]


def main():
    files = sorted(glob.glob(os.path.join(folder, "*.parquet")))
    sights = [f for f in files if os.path.basename(f).startswith("sight-")]
    found = []
    with ProcessPoolExecutor(max(1, (os.cpu_count() or 2) - 2)) as pool:
        for some in pool.map(one_file, [f for f in files if f not in sights], chunksize=4):
            found += some
    for n, (name, en, zh, lat, lon, radius) in enumerate(ADDED):
        size = float(f"{math.pi * (radius / 1000) ** 2:.6g}")
        # As well known as can be: it was written down by hand.
        row = (999, size, borders.SCALE, name, en if en != name else None, zh if zh != name else None, [circle(lat, lon, radius)])
        found.append(((int((lat + 90) // 2), int((lon + 180) // 2), f"+{n:04}"), row))
    found.sort(key=lambda f: f[0])
    print(len(found), "landmarks", flush=True)
    listed = duckdb.sql(f"SELECT id, y, x, name, en, zh FROM read_parquet({sights}) ORDER BY id").fetchall()
    # One place listed twice stands within about 50 m of itself under the same name.
    once = {}
    for key, y, x, name, en, zh in listed:
        if key not in DROPPED:
            once.setdefault((round(y * 2000), round(x * 2000), name.lower()), (y, x, *(RENAMED.get(key) or rule.spelled(name, en, zh))))
    print(len(once), "sights of", len(listed), "listed", flush=True)
    about = {
        "id": file_id,
        "release": release,
        "source": f"Overture Maps Foundation, base, buildings and places, release {release}",
        "credit": "© OpenStreetMap contributors, Overture Maps Foundation",
        "licence": "ODbL-1.0 (landmarks); CDLA-Permissive-2.0, Apache-2.0 and CC0-1.0 (sights)",
        "inputs": "\n".join(f"{sha256(f)}  {os.path.basename(f)}" for f in [*files, CORRECTIONS]),
    }
    notices = os.path.join(HERE, "landmark-notices.txt")
    with open(notices, encoding="utf-8") as f:
        about["notices"] = f.read()
    landmarks.write(
        out, about, (row for _, row in found),
        ((y, x, name, en if en != name else None, zh if zh != name else None) for y, x, name, en, zh in once.values()),
    )
    with open(out, "rb") as plain, open(f"{out}.gz", "wb") as packed, gzip.GzipFile("", "wb", 9, packed, mtime=0) as squeezed:
        shutil.copyfileobj(plain, squeezed, 1 << 20)
    for path in (out, f"{out}.gz"):
        print(os.path.getsize(path), sha256(path), os.path.basename(path))


if __name__ == "__main__":
    main()

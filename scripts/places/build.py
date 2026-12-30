"""The border file from an extract of Overture (fetch.py): build.py <folder> <release> <id> <out>.
Writes <out> and <out>.gz; the same extract gives the same bytes."""
import gzip
import hashlib
import os
import shutil
import sys

import duckdb
import numpy as np
import shapely

import borders
import rule

folder, release, file_id, out = sys.argv[1:]
# Degrees: about 200 m for towns, 500 m for what is larger, and never more than a twentieth of the area's side.
TOWN, LARGER, SIDE = 0.002, 0.005, 0.05


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        while block := f.read(1 << 20):
            digest.update(block)
    return digest.hexdigest()


db = duckdb.connect(config={"threads": 4, "memory_limit": "5GB"})
division = f"read_parquet('{folder}/division.parquet')"
rows = db.execute(f"""
    SELECT a.id, a.subtype, a.country, a.name, a.en, a.zh, d.region, d.class, d.population, a.outline
    FROM read_parquet('{folder}/area.parquet') a LEFT JOIN {division} d USING (id) ORDER BY a.id""").fetchall()
above = db.execute(f"""
    SELECT id, subtype, country, name, en, zh FROM {division}
    WHERE subtype IN ('region', 'country', 'dependency') ORDER BY id""").fetchall()
rows = [(*r[:3], *rule.spelled(*r[3:6]), *r[6:]) for r in rows]
above = [(*r[:3], *rule.spelled(*r[3:6])) for r in above]
print(len(rows), "areas", flush=True)


def names(name, en, zh):
    return name, en if en != name else None, zh


# A dependency's own name comes before that of the country it belongs to.
countries = {}
for kind in ("country", "dependency"):
    for _, subtype, code, name, en, zh in above:
        if subtype == kind:
            countries[code] = names(name, en, zh)
country_id = {code: n for n, code in enumerate(sorted(countries), 1)}
region_names = {key: names(name, en, zh) for key, subtype, _, name, en, zh in above if subtype == "region"}
region_names["London"] = ("London", None, "伦敦")
region_id = {key: n for n, key in enumerate(sorted(region_names), 1)}


def valid(g):
    return shapely.make_valid(g, method="structure", keep_collapsed=False)


fine = shapely.from_wkb([bytes(r[9]) for r in rows])
town = np.array([r[1] in ("locality", "localadmin") for r in rows])
size = shapely.area(fine)
tolerance = np.minimum(np.where(town, TOWN, LARGER), np.sqrt(np.maximum(size, 1e-12)) * SIDE)
rough = valid(shapely.transform(valid(shapely.simplify(fine, tolerance, preserve_topology=True)), lambda c: np.round(c, 4)))
gone = shapely.is_empty(rough)
rough[gone] = fine[gone]
bounds = shapely.bounds(rough)


def polygons(g):
    if g.geom_type == "Polygon":
        return [g]
    return [p for part in getattr(g, "geoms", []) for p in polygons(part)]


def rings(g):
    found = []
    for p in polygons(g):
        for ring in shapely.get_rings(p):
            found.append([tuple(c) for c in np.round(shapely.get_coordinates(ring) * borders.SCALE).astype(np.int64).tolist()])
    return found


x0, y0, x1, y1 = rule.LONDON_BOX
order, areas = {}, []
for n, (key, kind, code, name, en, zh, region, cls, population, _) in enumerate(rows):
    if code not in country_id:
        print("no country:", code, name)
        continue
    if kind == "region":
        region = key
    if region not in region_id:
        region = None
    b = bounds[n]
    if code == "GB" and (en or name) in rule.LONDON and x0 <= b[0] and y0 <= b[1] and b[2] <= x1 and b[3] <= y1:
        region = "London"
    # To nine figures, so that two areas with one outline are the same size.
    place = rule.rank_key(kind, code, en or name, cls, float(f"{size[n]:.9g}"), population, key)
    if place is not None:
        order.setdefault(code, []).append((place, n))
    called = region_names[region][1] or region_names[region][0] if region else None
    areas.append((n, code, region, *rule.renamed(code, called, name, en, zh)))
rank = {n: r for ranked in order.values() for r, (_, n) in enumerate(sorted(ranked), 1)}

# Neighbours beside each other in the file, in strips of two degrees.
areas.sort(key=lambda a: (int((bounds[a[0]][1] + 90) // 2), int((bounds[a[0]][0] + 180) // 2), rows[a[0]][0]))
about = {
    "id": file_id,
    "release": release,
    "source": f"Overture Maps Foundation, divisions, release {release}",
    "credit": "© OpenStreetMap contributors, Overture Maps Foundation",
    "licence": "ODbL-1.0",
    "inputs": "\n".join(f"{sha256(os.path.join(folder, f))}  {f}" for f in ("area.parquet", "division.parquet")),
}
borders.write(
    out,
    about,
    [(country_id[c], c, int(c not in rule.NO_SHORE), *countries[c]) for c in sorted(countries)],
    [(region_id[r], *region_names[r]) for r in sorted(region_names)],
    ((country_id[c], region_id.get(r), rank.get(n), *names(*called), rings(rough[n])) for n, c, r, *called in areas),
)
with open(out, "rb") as plain, open(f"{out}.gz", "wb") as packed, gzip.GzipFile("", "wb", 9, packed, mtime=0) as squeezed:
    shutil.copyfileobj(plain, squeezed, 1 << 20)
for path in (out, f"{out}.gz"):
    print(os.path.getsize(path), sha256(path), os.path.basename(path))

"""What the landmark file is made of, from one Overture release's public bucket:
fetch_landmarks.py <release> <folder> [part ...].
About 110 GB are read, most of it the outlines of buildings, and under 2 GB kept. Each file of the
bucket is kept as a file of its own, and one that is there already is not fetched again."""
import os
import sys
from concurrent.futures import ThreadPoolExecutor

import duckdb

import sights

release, folder, *parts = sys.argv[1:]
BASE = f"s3://overturemaps-us-west-2/release/{release}/"
LANGUAGES = "coalesce(cardinality(names.common), 0)"
# (subtype, class) of the areas and points that are landmarks; every protected area is one as well.
KINDS = {
    "land_use": [
        ("park", "park"), ("horticulture", "garden"), ("pedestrian", "plaza"), ("education", "university"),
        ("education", "college"), ("medical", "hospital"), ("recreation", "stadium"), ("recreation", "marina"),
        ("entertainment", "theme_park"), ("entertainment", "zoo"), ("religious", "religious"),
    ],
    "land": [("sand", "beach"), ("physical", "peak"), ("physical", "valley"), ("physical", "cliff"), ("land", "islet")],
    "water": [("physical", "cape"), ("physical", "bay"), ("physical", "waterfall"), ("water", "fountain")],
    "infrastructure": [
        ("pier", "pier"), ("transit", "railway_station"), ("airport", "international_airport"), ("airport", "airport"),
        ("airport", "regional_airport"), ("tower", "observation"), ("tower", "communication_tower"),
        ("pedestrian", "viewpoint"), ("pedestrian", "artwork"), ("bridge", "bridge"), ("bridge", "movable"),
        ("water", "fountain"),
    ],
}
THEMES = {"building": "theme=buildings/type=building", "sight": "theme=places/type=place"}

db = duckdb.connect(config={"threads": 24, "memory_limit": "6GB", "preserve_insertion_order": False})
db.execute("INSTALL httpfs; LOAD httpfs; INSTALL spatial; LOAD spatial; SET s3_region='us-west-2'; SET http_timeout=120000; SET http_retries=8")


def query(part, path):
    names = "names.primary AS name, names.common['en'] AS en, names.common['zh'] AS zh"
    if part == "sight":
        return f"""SELECT id, {names}, basic_category AS kind, taxonomy.primary AS class, ST_X(geometry) AS x, ST_Y(geometry) AS y,
                   list_sort(list_distinct(list_transform(sources, lambda s: s.dataset || ' ' || coalesce(s.license, '')))) AS sources
            FROM read_parquet('{path}') WHERE confidence > 0.7 AND names.primary IS NOT NULL
            AND coalesce(operating_status, 'open') <> 'permanently_closed' AND {sights.sql('basic_category', 'taxonomy.primary')}"""
    # Points and lines are only found by nearness, which asks for 5 languages.
    which = f"{LANGUAGES} >= 1"
    if part != "building":
        kinds = " OR ".join(f"(subtype = '{s}' AND class = '{c}')" for s, c in KINDS[part])
        which = (f"names.primary IS NOT NULL AND ({kinds} OR subtype = 'protected')"
                 f" AND (ST_GeometryType(geometry)::VARCHAR LIKE '%POLYGON' OR {LANGUAGES} >= 5)")
    return f"""SELECT id, subtype, class, {names}, {LANGUAGES} AS languages,
               list_sort(list_distinct(list_transform(sources, lambda s: s.dataset))) AS sources,
               ST_AsWKB(ST_SimplifyPreserveTopology(geometry, 0.00002)) AS outline
        FROM read_parquet('{path}') WHERE {which}"""


def keep(job):
    part, n, path = job
    out = os.path.join(folder, f"{part}-{n:03}.parquet")
    if not os.path.exists(out):
        db.cursor().execute(f"COPY ({query(part, path)} ORDER BY id) TO '{out}.part' (FORMAT parquet, COMPRESSION zstd)")
        os.rename(f"{out}.part", out)
    print(part, n, flush=True)


os.makedirs(folder, exist_ok=True)
jobs = []
ALL = ["sight", *KINDS, "building"]
if set(parts) - set(ALL):
    sys.exit(f"the parts are {', '.join(ALL)}")
for part in parts or ALL:
    theme = THEMES.get(part, f"theme=base/type={part}")
    paths = [r[0] for r in db.execute(f"SELECT file FROM glob('{BASE}{theme}/*.parquet') ORDER BY 1").fetchall()]
    jobs += [(part, n, path) for n, path in enumerate(paths)]
with ThreadPoolExecutor(3) as pool:
    list(pool.map(keep, jobs))
print("done", len(jobs), "files")

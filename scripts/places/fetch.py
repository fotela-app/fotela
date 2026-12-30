"""The land borders and names of one Overture release, from its public bucket: fetch.py <release> <folder>.
About 5 GB are read and 1.2 GB kept; a file that is there already is not fetched again."""
import os
import sys

import duckdb

release, folder = sys.argv[1:]
KINDS = "('country','dependency','region','county','localadmin','locality')"
BASE = f"s3://overturemaps-us-west-2/release/{release}/theme=divisions/"
db = duckdb.connect(config={"threads": 4, "memory_limit": "5GB"})
db.execute("INSTALL httpfs; LOAD httpfs; INSTALL spatial; LOAD spatial; SET s3_region='us-west-2'; SET http_timeout=120000; SET http_retries=5")


def keep(name, query):
    path = os.path.join(folder, name)
    if not os.path.exists(path):
        db.execute(f"COPY ({query}) TO '{path}.part' (FORMAT parquet)")
        os.rename(f"{path}.part", path)
    print(name, flush=True)


keep("division.parquet", f"""
    SELECT id, subtype, class, country, population, names.primary AS name, names.common['en'] AS en, names.common['zh'] AS zh,
           list_filter(hierarchies[1], lambda h: h.subtype = 'region')[1].division_id AS region
    FROM read_parquet('{BASE}type=division/*.parquet') WHERE subtype IN {KINDS} ORDER BY id""")
keep("area.parquet", f"""
    SELECT division_id AS id, subtype, country, names.primary AS name, names.common['en'] AS en, names.common['zh'] AS zh,
           ST_AsWKB(ST_SimplifyPreserveTopology(geometry, 0.0005)) AS outline
    FROM read_parquet('{BASE}type=division_area/*.parquet') WHERE class = 'land' AND subtype IN {KINDS} ORDER BY id""")

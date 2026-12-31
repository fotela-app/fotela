"""Whether a border file names the places in expected.tsv as they are written there: check.py <file>.
check.py <file> <n> <out> also writes n points with what is found at each, for fotela's own lookup to be
held against (FOTELA_PLACES_POINTS, docs/architecture/place-names.md)."""
import os
import random
import sys

from borders import Borders, unpack

path = sys.argv[1]
file = Borders(path)
wrong = places = 0
with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "expected.tsv"), encoding="utf-8") as lines:
    for line in lines:
        if line.startswith("#"):
            continue
        group, place, lat, lon, want = line.rstrip("\n").split("\t")
        got = file.label(float(lat), float(lon)) or "-"
        places += 1
        if got != want:
            wrong += 1
            print(f"{group}: {place}: {got}, not {want}")
print(f"{places - wrong} of {places} places are named as expected")
for table in ("country", "region", "area"):
    several = file.db.execute(f"SELECT count(*) FROM {table} WHERE name || ifnull(en, '') || ifnull(zh, '') LIKE '%;%'").fetchone()[0]
    if several:
        wrong += several
        print(f"{several} names in {table} hold more than one spelling")

if len(sys.argv) > 2:
    count, out = int(sys.argv[2]), sys.argv[3]
    rnd = random.Random(1)
    last = file.db.execute("SELECT max(id) FROM area").fetchone()[0]
    with open(out, "w", encoding="utf-8") as f:
        for n in range(count):
            # Most of them at a corner of some area, up to 1.5 km off: where the answer is hardest.
            blob = file.db.execute("SELECT outline FROM area WHERE id = ?", (rnd.randint(1, last),)).fetchone()[0]
            lon, lat = rnd.choice(rnd.choice(unpack(blob)))
            lon, lat = round(lon + rnd.uniform(-0.014, 0.014), 6), round(lat + rnd.uniform(-0.014, 0.014), 6)
            found = file.find(lat, lon)
            print(lat, lon, *("-" if x is None else x for x in found), sep="\t", file=f)
sys.exit(wrong > 0)

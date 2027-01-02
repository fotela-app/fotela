"""How many of the public places in expected-landmarks.tsv a landmark file names: check_landmarks.py <file> <at least>.
Fails when fewer than <at least> are named, so that a new file is no worse than the last.
check_landmarks.py <file> <at least> <n> <out> also writes n points with what is found at each, for
fotela's own lookup to be held against (FOTELA_LANDMARKS_POINTS, docs/architecture/place-names.md)."""
import os
import random
import re
import sys

from landmarks import SIGHT_SCALE, Landmarks, unpack

path, least = sys.argv[1], int(sys.argv[2])
file = Landmarks(path)
right = alone = places = 0
with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "expected-landmarks.tsv"), encoding="utf-8") as lines:
    for line in lines:
        if line.startswith("#"):
            continue
        _, lat, lon, place, want = line.rstrip("\n").split("\t")
        landmark, sight = (" | ".join(x for x in n or () if x) for n in file.names(file.find(float(lat), float(lon))))
        places += 1
        alone += bool(re.search(want, landmark, re.I))
        if re.search(want, f"{landmark}\n{sight}", re.I):
            right += 1
        else:
            print(f"{place}: landmark {landmark or '-'}, sight {sight or '-'}")
print(f"{right} of {places} places are named, {alone} by the landmark alone")

if len(sys.argv) > 3:
    count, out = int(sys.argv[3]), sys.argv[4]
    rnd = random.Random(1)
    last = file.db.execute("SELECT max(id) FROM landmark").fetchone()[0]
    sights = file.db.execute("SELECT max(id) FROM sight").fetchone()[0]
    with open(out, "w", encoding="utf-8") as f:
        for n in range(count):
            # At a corner of a landmark or beside a sight, up to 80 m off: where the answer is hardest.
            if n % 2:
                scale, blob = file.db.execute("SELECT scale, outline FROM landmark WHERE id = ?", (rnd.randint(1, last),)).fetchone()
                lon, lat = rnd.choice(rnd.choice(unpack(blob, scale)))
            else:
                x, y = file.db.execute("SELECT x, y FROM sight WHERE id >= ? ORDER BY id LIMIT 1", (rnd.randint(1, sights),)).fetchone()
                lon, lat = x / SIGHT_SCALE, y / SIGHT_SCALE
            lon, lat = round(lon + rnd.uniform(-0.0008, 0.0008), 6), round(lat + rnd.uniform(-0.0008, 0.0008), 6)
            print(lat, lon, *("-" if x is None else x for x in file.find(lat, lon)), sep="\t", file=f)
sys.exit(right < least)

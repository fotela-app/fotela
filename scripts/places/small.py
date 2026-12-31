"""The small border files of fotela's tests, of countries that do not exist: small.py <folder>.
Writes small.1.db, small.2.db (a town renamed) and small.tsv: points, what is found, and the label."""
import os
import sys

import borders

folder = sys.argv[1]


def box(x0, y0, x1, y1):
    corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]
    return [(round(x * borders.SCALE), round(y * borders.SCALE)) for x, y in corners]


COUNTRIES = [
    (1, "XA", 1, "Westland", None, "西国"),
    (2, "XB", 1, "Ostland", "Eastland", None),
    # No town is looked for nearby.
    (3, "XC", 0, "Free Port", None, None),
]
REGIONS = [(1, "Upper Westland", None, "上西区"), (2, "Lower Eastland", None, None), (3, "Free Port", None, None)]


def areas(harbour):
    return [
        (1, None, None, "Westland", None, "西国", [box(10, 50, 11, 51)]),
        (1, 1, None, "Upper Westland", None, "上西区", [box(10, 50.5, 11, 51)]),
        # With a hole, and an island in it.
        (1, 1, 1, *harbour, [box(10.1, 50.6, 10.3, 50.8), box(10.15, 50.65, 10.25, 50.75), box(10.19, 50.69, 10.21, 50.71)]),
        # A quarter of it.
        (1, 1, 3, "Old Quay", None, None, [box(10.1, 50.6, 10.14, 50.64)]),
        # At the shore: the first is nearer, the second comes first.
        (1, 1, 4, "Ward A", None, None, [box(10.5, 50.98, 10.6, 51.001)]),
        (1, 1, 2, "Seatown", None, "海城", [box(10.5, 50.9, 10.6, 51.0005)]),
        # A council that is never the town, over a village of the same country.
        (1, 1, None, "Dune Council", None, None, [box(10.7, 50.7, 10.8, 50.8)]),
        (1, 1, 5, "Dune", None, None, [box(10.74, 50.74, 10.76, 50.76)]),
        # Overlaps Westland by a strip, as simplified outlines do.
        (2, None, None, "Ostland", "Eastland", None, [box(10.995, 50, 12, 51)]),
        (2, 2, None, "Lower Eastland", None, None, [box(10.996, 50, 12, 50.7)]),
        (2, 2, 1, "Grenzstadt", "Bordertown", "边城", [box(10.997, 50.6, 11.1, 50.65)]),
        (3, 3, None, "Free Port", None, None, [box(20, 10, 20.1, 10.1)]),
        (3, 3, 1, "Wharf District", None, None, [box(20.05, 10.05, 20.06, 10.06)]),
        # On both sides of the date line.
        (1, None, 6, "Dateline Island", None, None, [box(179.9, -17, 180, -16.9), box(-180, -17, -179.9, -16.9)]),
        # Where the browser walk's made-up photo `turned.jpg` was taken.
        (2, 2, 7, "Lindenau", "Lindenfield", "林登", [box(13.3, 52.4, 13.5, 52.6)]),
    ]


POINTS = [
    (50.62, 10.2), (50.61, 10.11), (50.67, 10.2), (50.7, 10.2), (50.55, 10.9), (50.2, 10.5), (50.75, 10.75), (50.71, 10.71),
    (51.0018, 10.55), (51.0095, 10.55), (51.02, 10.55), (50.8995, 10.55), (50.8, 10.3041), (50.8, 10.309),
    (50.62, 10.9965), (50.62, 10.998), (50.3, 10.9955), (50.62, 11.05), (50.9, 11.5),
    (10.055, 10.055), (10.055, 20.055), (10.0497, 20.055), (10.055, 20.105), (-16.95, 179.95), (-16.95, -179.95), (0, 0), (52.52, 13.405),
]
for n, harbour in ((1, ("Hafen", "Harbour", "港城")), (2, ("Hafen", "New Harbour", "新港城"))):
    about = {
        "id": f"small.{n}", "release": "none", "source": "made up for tests", "credit": "nobody", "licence": "CC0-1.0", "inputs": "",
    }
    borders.write(os.path.join(folder, f"small.{n}.db"), about, COUNTRIES, REGIONS, areas(harbour), page_size=1024)
file = borders.Borders(os.path.join(folder, "small.1.db"))
with open(os.path.join(folder, "small.tsv"), "w", encoding="utf-8", newline="\n") as f:
    for lat, lon in POINTS:
        print(lat, lon, *("-" if x is None else x for x in file.find(lat, lon)), file.label(lat, lon) or "-", sep="\t", file=f)

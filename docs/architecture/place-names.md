---
title: Place names
status: current
last_reviewed: 2027-01-01
applies_to: [scripts/build-places.sh, scripts/build-landmarks.sh, scripts/places/, crates/fotela-index/src/place.rs, crates/fotela-store/src/places.rs, crates/fotela-core/src/places.rs, crates/fotela-core/src/landmarks.rs, crates/fotela-core/tests/places.rs, crates/fotela-core/tests/fixtures/places/, crates/fotela/src/places.rs, crates/fotela/tests/places_serve.rs, web/src/screens/console/Places.tsx, web/src/screens/viewer/place.ts, web/walk/scenarios/places.ts]
---

# Place names

A photo with a position can say where it was taken in words: the town, the region and the country
(OpenSpec `place-names`). `serve` looks each position up itself, in one file of the world's
administrative borders, so no position is sent anywhere. The file is published in a release of
fotela's own, and **nothing is downloaded until an administrator asks** (Administration → Place
names). Nothing about it is truth: the file and what was found in it are caches.

A second file, of landmarks, can be turned on as well ([Landmarks](#landmarks), OpenSpec
`landmark-names`): a photo is then also said to be in a park or a museum, or near a monument.

## The file is the setting

Place names are on while `serve` has a border file open and off while it has none. There is no
other flag. The files are in `db/places/` in the cache folder, one `<id>.db` each
(`fotela_store::PlacesFolder`). The folder is not backed up. With the file lost (the cache folder
deleted, or a restored copy) place names are off until an administrator turns them on again, which
downloads it. After a rebuild of the index nothing is stored, and the worker looks every photo up
again.

At start, before anything is served, `PlacesDesk::open` removes what an interrupted download left
(`*.part`) and takes up the file this build knows, or else the last by name that opens. The others
are removed. When no file there opens, place names are off and the state says why (`damaged`).

## Downloading and updating

This build knows one file: its id, address, size, SHA-256 and unpacked size
(`fotela_core::known_places`). The file is 82 MB to download and 125 MB on the disk. An
administrator's request starts the download on a thread of its own. It is no job of the desk, so
other jobs run beside it, and it is not tried again by itself.

`PlacesFolder::install` fetches over HTTPS only (TLS 1.3, redirects included), checks certificates
against the system's own store, and gives up after 30 s without a connection or 60 s without a
byte. It unpacks as it reads, into `<id>.db.part`, and renames that to `<id>.db` only when the size
and SHA-256 of the download and the unpacked size are the published ones. It stops at the first
byte too many, so that a small download cannot fill the disk. A file that then does not open is
removed.

A newer build may know a newer file. The page then offers the update (`update` in the state) and
downloads nothing until asked. The file in use goes on being used until the new one takes its
place, and every photo is then looked up again in the new one.

## The file

A SQLite database with `user_version` 1. `scripts/places/borders.py` writes it, and
`fotela_core::Borders` (`crates/fotela-core/src/places.rs`) reads it, read-only.

| Table | Columns | What it holds |
| --- | --- | --- |
| `about` | `key`, `value` | `id`, `release` (of Overture), `source`, `credit`, `licence`, `inputs` (the SHA-256 of each file of the extract) |
| `country` | `id`, `code`, `shore`, `name`, `en`, `zh` | Countries and dependencies. `shore` 0: no town is looked for nearby |
| `region` | `id`, `name`, `en`, `zh` | Regions |
| `area` | `id`, `country`, `region`, `rank`, `name`, `en`, `zh`, `outline` | The outlines. An area with a `rank` can be the town; one without never is |
| `box` | `id`, `x0`, `x1`, `y0`, `y1` | An R*Tree of each area's bounding box |

`name` is the local name; `en` and `zh` are there when the file has them.

**An outline** is a row of closed rings. Each ring is its number of points and then, for each
point, x (longitude) and y (latitude) as the step from the point before, the first point of a ring
from zero. The unit is 1/10000 degree, about 11 m. A step is zigzag encoded, and every number is written 7 bits a
byte, low bits first. A point is inside an area by the even-odd rule over all its rings, so a hole
is outside and an island in the hole is inside.

The reader refuses a file of another format or with a table missing, and says why without its path.
A damaged outline is an error, not a panic.

## Looking a position up

`Borders::find` gives the rows of a town, a region and a country, each possibly none.

1. Of the areas that hold the point, the **smallest decides the country**. Areas of other countries
   are left out, because simplified outlines overlap at borders.
2. The **town** is the area with the lowest rank among those left.
3. If no area there has a rank, the **shore rule** looks for a town nearby: within 1 km when the
   point is in no area at all, and within 500 m when it is inside a region or a country, and then
   only a town of that country. For a point in no area, the nearest one decides the country. Among the towns of that country no more than 100 m farther than the
   nearest, the lowest rank wins. It does not apply in countries whose `shore` is 0.
4. **Region and country are the town's own.** With no town, the region is that of the smallest area
   that holds the point and has one.

A position that nothing holds is stored too, with all three empty, so that it is not asked again.

`Borders::place` turns the rows into names, from the town out. It leaves out a part that is called
as one before it (by its English name, or by the local one where there is none).

## The rank

`scripts/places/rule.py` decides which area is the town, and writes it into the file as `rank`,
counted within each country. It orders areas by their kind first (a locality that Overture calls a
city, town, village or hamlet before the local administration, then other localities, then the
county), then by class, size and population. Some countries differ: in China and Portugal the county
is the town, and in others the county comes before a locality with no class. The lists are in the
script. Where Overture gives several spellings in one name, one is kept: for Chinese the first in
simplified characters, else the first. It also puts some names right by hand: London's boroughs are in the region London,
Canberra's districts lose "District of", and words such as "Municipality" are dropped from English
names.

The ideas come from Nominatim and from Immich ReverseGeo. No code and no table of either is used.

## How good it is

The 151 known places of `scripts/places/expected.tsv` are all named as expected. In seven countries
(Austria, Switzerland, the Netherlands, Spain, Italy, Brazil, Indonesia) the municipality is the
right one for 97.2% of points. In Australia it is 46%, because the municipalities there are councils
and "Sydney" is what people say.

Known to be weak:

- Towns in England without an outline of their own show their county.
- Australia shows councils.
- Some cities show a district name.

## Making and publishing the file

`scripts/build-places.sh <output-dir>` is a maintainer's step. It reads the Overture Maps release
named in `scripts/places/pins.sh` (the land areas of countries, dependencies, regions, counties,
local administrations and localities), simplifies the outlines, writes the file and a gzipped copy
of it, and checks the file against `expected.tsv` and that no name still holds two spellings split
by `;`. Only a file that passes gets its name. The script then prints the lines to paste into
`known` (`crates/fotela-core/src/places.rs`). Its packages are pinned in
`scripts/places/requirements.txt`. It was tried on macOS (arm64) only.

**Keep the extract.** Overture keeps only its last two releases, so an older one cannot be fetched
again. The same extract gives the same bytes, and `about.inputs` names it by SHA-256.

The id is the Overture release's date and a counter. How a file is published is in
[CI and releases](../guides/ci-and-releases.md#the-border-files-release).

## Landmarks

The landmark file is the border file again with other contents: a file of its own, a release of its
own, and a switch of its own on the same page. What the sections above say of the download, of the
update, of a damaged file and of the start holds for it too, with these differences:

- Its files are in `db/places/landmarks/` (`PlacesFolder::landmarks`), and this build knows one
  (`fotela_core::known_landmarks`): 295 MB to download and 522 MB on the disk, with 2.1 million
  landmarks and 3.5 million sights.
- **Landmarks are a part of place names.** They can be turned on only while place names are on, and
  turning place names off deletes both files. With a landmark file and no border file (its download
  was interrupted, or it is damaged) no landmark is shown.
- Either file comes, goes or is replaced without the other being looked up again: what was found in
  each is in a table of its own.

### The landmark file

A SQLite database with `user_version` 1 and `about.kind` `landmarks`, which the border file does not
have, so that one is never taken for the other. `scripts/places/landmarks.py` writes it and is the
reference for the lookup; `fotela_core::Landmarks` (`crates/fotela-core/src/landmarks.rs`) reads it,
read-only.

| Table | Columns | What it holds |
| --- | --- | --- |
| `about` | `key`, `value` | As in the border file, with `kind` and `notices` (the notices of the sights' sources, in full) |
| `landmark` | `id`, `languages`, `km2`, `scale`, `name`, `en`, `zh`, `outline` | Named parks, protected areas, lakes, buildings, peaks, bridges and so on. `languages`: in how many its name is known. `km2`: its size, or null for a point or a line. `scale`: parts of a degree the outline is in |
| `box` | `id`, `x0`, `x1`, `y0`, `y1` | An R*Tree of each landmark's bounding box |
| `sight` | `id`, `x`, `y`, `name`, `en`, `zh` | Single points: museums, monuments, places of worship, viewpoints. `x`, `y` in 1/100000 degree |

An outline is written as in the border file. It is in 1/10000 degree for areas of
1 km² and more, and in 1/100000 (about 1 m) for smaller ones, buildings, points and lines: a photo
is often taken a few metres inside a small park, and the rough outline put it outside. A sight's id is the number of its square of 1/100
degree times 4096, plus a counter, so that the sights near a point are read without an index.

### Which landmark, and which sight

`Landmarks::find` gives the row of a landmark and of a sight, each possibly none.

**The landmark.** How many languages name a thing stands for how well known it is, which is what
picks Hyde Park and not the flower bed in it.

1. Everything that holds the point counts with its number of languages. Something that does not
   hold it counts too when it is within 50 m and named in 5 languages or more, for less the farther it is
   (`languages × (1 − metres / 60)`).
2. The greatest weight wins when it is 2 or more. Of two that weigh the same, the smaller area wins.
3. Otherwise it is the smallest named area that holds the point.

**The sight** is the nearest one within 30 m. It is shown with "near", because a position is often
off by that much.

What is shown leaves out a landmark called as the town, region or country, and a sight called as
any of the rest, in any language: a sight is often listed under one name only. The town always stays,
so that an app that does not know landmarks loses nothing.

### What is in it

`scripts/build-landmarks.sh <output-dir>` is a maintainer's step, as `build-places.sh` is. It reads
Overture's base theme (land use, land, water, infrastructure), its buildings with a name in another
language, and its places of the kinds in `scripts/places/sights.py`, all of the release in
`pins.sh`.

- **No shops, restaurants or hotels**, and no list of what else is near (decided by the user on
  2027-01-01).
- Islands are left out, and so are areas over 2,000 km², which say no more than the region does;
  national parks count up to 25,000 km².
- Only outlines under the ODbL or in the public domain: Overture also has buildings under other
  licences, and they are not taken.

`scripts/places/corrections.tsv` adds, renames and drops single places by hand. The file is made
better there, and the next file has it. `scripts/places/expected-landmarks.tsv` holds 73 public
places with what each is to be called. The build refuses a file that names fewer of them than
`LANDMARKS_AT_LEAST` in `pins.sh`, so that a new file is never worse than the last. The first file
names 67 of them, 65 by the landmark alone. Known to be weak: in an ordinary street of a city there
is often nothing to name, and then the town stands alone as before.

## What is stored, and when it counts

The index table `asset_place` ([index](index.md)) holds, for each looked-up asset, the position,
the file's id and the rows found. It never holds names. What is stored counts only while the asset
still has that position **and** the file named is the one open. So a changed position never shows
the old place, and a new file never gives a row of the old one. `asset_landmark` is the same for
the landmark file, with the rows of the landmark and the sight.

**The changes feed.** When what was found is stored or removed (`put_places`, `put_landmarks`, `clear_looked`), an
asset that has a name now or had one before is stamped in the same transaction, so that an app that
follows the feed reads it again. So its names come, change or go there, and a new file stamps it even
when the names stay the same. A position with no name, before and after, stamps nothing.

## The worker

Two threads of `serve` (`crates/fotela/src/places.rs`), one for each file, each with a desk of its
own (`App::desk`). They are the same code, and what follows is true of both, with
`Instance::landmarks_put` for landmarks. While place names are on the thread looks up the
positions that have nothing stored for the open file, 300 at a time, and looks again when the index
changes. It looks up off the writer thread and stores each page in a short `Writer::run` closure
(`Instance::places_put`), giving way to requests (`quiet.rs`). An upload's import waits for no
lookup, only for a page that is being stored. After an error the worker waits a minute.

While place names are off it removes what was stored, also a page at a time
(`Instance::looked_clear`). It does so from what is in the index, so a removal that a restart
interrupted goes on at the next start.

While the server is [look only](operator-channel.md) it writes nothing.

Measured on 2026-12-30 (release build, a Mac, `cargo run --release -p fotela-core --example bench
-- places <border file> <points> 100000`; `landmarks` with the landmark file does the same for it): 100,000 photos took 114 s on the background thread,
1.1 ms each. The writer thread was held 7.9 ms at most at a time. Removing them took 0.4 s in all. Landmarks, measured on
2027-01-01 at points beside landmarks and sights: 4.0 s for 100,000 photos, 3.6 ms for the slowest
lookup, and the writer thread held 6.7 ms at most at a time.

## The routes

All seven are an administrator's, from the page. No password is asked again. The six `POST`s take
`{}`, are [fixed](fixed-settings.md) by `places`, and are refused while the server is look only.

| Route | What it does |
| --- | --- |
| `GET /api/admin/places` | The state |
| `POST /api/admin/places/on` | Turns place names on, updates the borders, or tries again. With the known file already in use it changes nothing. 409 while a download runs |
| `POST /api/admin/places/cancel` | Ends a download. What was in use stays |
| `POST /api/admin/places/off` | Ends a download, deletes the files, and lets the worker remove the names; of landmarks too. 500 when a file could not be deleted |
| `POST /api/admin/places/landmarks/on` | The same as `on` for landmarks. 409 also while place names are off |
| `POST /api/admin/places/landmarks/cancel` | Ends a download of landmarks |
| `POST /api/admin/places/landmarks/off` | As `off`, for landmarks alone. The towns stay |

Each answers the state: `on`; `offered` (`id`, `download`, `size`); `update`; `removing`; and, when
there is one, `download` (`done`, `total`), `failed` (why the last download failed), `damaged`,
`waiting` (photos still to be looked up) and `file` (`id`, `release`, `size`). `landmarks` holds the
same fields for the landmark file.

The page is `web/src/screens/console/Places.tsx` ([the web page](web-page.md) §32.9c).

## Who sees the names

A name says no more than the position does, so an account is given `place` in an asset's detail
exactly when it is given `gps`, in the detail route and in the changes feed. What a client does with
it is in [the app contract](../reference/app-contract.md).

## Encrypted data directories

The files in `db/places/` are kept plain, because they are the same for everybody. What was found
for each photo is in the index, which is encrypted there.

## The licence

The borders are from the Overture Maps Foundation's divisions, under the Open Database License (ODbL)
1.0. The credit is "© OpenStreetMap contributors, Overture Maps Foundation". The file carries it
(`about.credit`, `about.licence`), and the page shows it.

The landmarks are under the ODbL too, with the same credit. The sights are Overture's places, which
are under CDLA-Permissive-2.0, Apache-2.0 (Foursquare) and CC0 (accepted by the user on 2027-01-01).
They are a table of their own and are not joined to the landmarks. The notices they ask for are in
`scripts/places/landmark-notices.txt`, go into the file (`about.notices`) and belong in the notes of
its release.

## Tests

- `crates/fotela-core/tests/fixtures/places/` has small files of countries that do not exist
  (`small.1.db`, `small.2.db` with a town renamed, and `small.tsv` with what each point is to give),
  made by `scripts/places/small.py`. `crates/fotela-core/tests/places.rs` holds the lookup to them.
- The same file has one test against the published file: set `FOTELA_PLACES_FILE` to it, unpacked,
  and `FOTELA_PLACES_POINTS` to points that `scripts/places/check.py <file> <n> <out>` wrote.
  Without both it prints NOT TESTED. `landmarks.1.db`, `landmarks.2.db` and `landmarks.tsv` are the
  same for landmarks, with `FOTELA_LANDMARKS_FILE` and `FOTELA_LANDMARKS_POINTS`, the points written by
  `scripts/places/check_landmarks.py <file> <at least> <n> <out>`.
- The download is tested in `crates/fotela-store/src/places.rs` against a local HTTPS server, the
  routes and the worker in `crates/fotela/src/places.rs` with a stand-in download, and the real
  `serve` in `crates/fotela/tests/places_serve.rs` with a small file put into `db/places/`. None of
  them goes out to the network, and neither does the browser walk (`web/walk/scenarios/places.ts`).

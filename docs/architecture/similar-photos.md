---
title: Similar photos
status: current
last_reviewed: 2027-01-01
applies_to: [crates/fotela-media/src/similar/, crates/fotela-index/src/similar.rs, crates/fotela-core/src/similar/, crates/fotela-core/tests/similar.rs, crates/fotela-core/tests/similar_keep.rs, crates/fotela/src/similar/, crates/fotela/tests/similar_work.rs, crates/fotela/tests/similar_decide.rs, crates/fotela/tests/similar_kept.rs, web/src/similar/, web/src/screens/Duplicates.tsx, web/src/screens/KeptGroups.tsx, web/src/screens/console/Duplicates.tsx]
---

# Similar photos

`serve` finds photos of one library that are copies of each other, or different shots of one
moment (OpenSpec `similar-photos`). The page shows them as groups, and a person decides what to
keep. What is found of each photo is a cache under `derived/`. The groups are worked out from it in
memory and are never stored. Only a person's decision goes into the journal.

It is off until an administrator turns it on (`POST /api/admin/similar`). Only images are looked
at. Videos, photos in the trash and photos waiting for review are left out
(`fotela_index::similar_photos`). Photos of two libraries are never compared.

## The three steps

`fotela_core::similar::LibrarySimilar` runs them. The work on pixels is in
`crates/fotela-media/src/similar/`.

1. **Fingerprint** (`fingerprint.rs`). The 256 px thumbnail is shrunk to a grid of 17 by 16 grey
   cells. Each of the 256 bits says whether a cell is brighter than its left neighbour. Two photos
   are the same picture when at most 20 bits differ (`MAX_DISTANCE`), straight or mirrored. A flat
   picture (under `MIN_STEPS` steps of brightness) has no fingerprint. A new fingerprint is held
   against every other one of the library.
2. **Nearest by vector.** This uses the vectors that [search](search.md) made. Each photo is
   compared with all others of its library that have one, and the 50 nearest are taken
   (`NEAREST`). Photos are compared in blocks of 1000. Vectors of up to 256 MiB are held in memory;
   a larger table is read in parts.
3. **Line up** (`lineup.rs`). Each of those 50 is laid over the photo, unless the fingerprint
   already matched the two, the capture times say they are two shots, or one is a RAW and the
   other is not. Corner points are found at several sizes of the 256 px thumbnail and matched. One
   turn, size and shift is fitted to the matches. The two are one picture when the blurred overlap
   correlates at 0.98 or more (`MIN_MATCH`). This finds crops, added borders and slight turns. It
   also says which of the two shows the whole picture.

Without a vector a photo gets step 1 only, so only copies that a fingerprint matches are found.
Only the fingerprint finds mirrored pictures: lining up fits no mirror, so a mirrored crop is missed.

## What is kept of each photo

One entry per content hash, of the kind `similar-v1` (the number is `similar::VERSION`). It is
sealed in an [encrypted data directory](encrypted-mode.md) and removed by a purge.

| Field | What it holds |
| --- | --- |
| `orientation` | The orientation the photo had |
| `prints` or `flat` | The two fingerprints, or that the picture is flat |
| `same` | Content hashes whose fingerprint matched |
| `compared` | The identity of the vectors used, and the hashes that lined up, with the whole side |
| `quality` | What was measured of the original, or that it cannot be decoded |

An entry is written after each change, so a kill costs the photo in hand. Other photos are named
by content hash, because a merge changes asset ids. A photo is looked at again when:

- it has no entry, or its entry does not parse;
- its orientation changed (the whole entry is made again);
- the vectors in use have another identity (`compared` only);
- it comes back (out of the trash, say) while the worker holds the library and other photos were
  fingerprinted since it left (fingerprint matches and `compared`);
- `similar::VERSION` changed. The old kind is then no longer read.

A photo that no thumbnail can be made of is passed over. It is tried again after `serve` restarts
or the looking is turned off and on.

## Capture times

`rules::times` uses the time the file records (the sidecar's `exif` value), not a person's
correction, because a copy keeps the time of its original or loses it. With two offsets the two
instants are compared, else the two local times.

| The two times | Result |
| --- | --- |
| Same second, same number of pixels | The pictures decide, and a match is less certain (`same_second`): it may be a fast burst |
| Same second, other sizes | The pictures decide |
| 1 to 60 s apart | Two shots, never copies |
| Over 60 s, the same camera make and model, not a whole number of quarter hours | Two shots, never copies |
| Anything else, or a time is missing | The pictures decide |

A whole number of quarter hours is allowed because a time zone shifts a time by such a step. The
limits (60 s, 15 minutes) are constants in `rules.rs`. The figures of the trial below do not cover
them.

## RAW and JPEG

A RAW here is a DNG (`fotela_media::developed_at_size`). It is never compared with another kind by
its picture. `rules::raw_pairs` gives it its JPEG (or other non-DNG image) instead: the same camera
make and model, the same file name up to the first dot (ignoring case), and the same second. Each
picture is used once, the largest first. The RAW then also matches what its picture matches by
fingerprint or lining up (the `how` of such a match is `raw`). Without a camera, a name or a time there is no pair.

## What a group is

**Copies** are all photos that hang together through matches, so a chain of matches is one group.
**Shots** are a first photo and the later ones within 60 s of it whose vector is alike to the
first's. Each is held against the first only, so a long burst is not one endless group. Of a group
of copies only the earliest takes part in shots.

Shots need a score of 0.92 or more (`near_limit`). It is known for one model only, the packs whose
identity begins `eg2q8-`. With another model there are no shots, and the state says
`model_unmeasured`.

A group in which every two photos are held by a decision is not listed. A group's id is the
smallest asset id in it, and the list starts with the newest import. A group is listed once its
photos are measured. It is marked less certain (`uncertain`) when a decision already holds some of
its photos (`kept_before`), and for copies also when it has a RAW pair (`raw_pair`), a pair of one
second (`same_second`), or only lining up holds it together (`lined_up`). Shots are marked
`not_measured` when one of them has no quality, as a DNG never has: the page then calls none the
sharpest, and "Keep sharpest" for many groups leaves the group out unless a person includes it. The
other choices do not ask about it.

## The four choices

Each group names a **largest** (pixels, then bytes), a **smallest**, a **best** and a
**recommended** photo (`choose.rs`).

The best is the largest RAW of a pair. Without one it is the photo of the best quality, then the
largest. `quality.rs` measures the original, for photos in a group only and never for a DNG. It
ranks by: the size at which fine detail still holds, not enlarged, less JPEG compression, less
burnt out or black. If one photo of a group has no measure, none is used for the group. The line
that says when detail holds (`HOLDS`, 0.65) was set on generated pictures only. It was not tried on
real photos.

The recommendation narrows the group step by step until one is left. A step that would leave
nobody is passed over.

| Copies | Reason | Shots | Reason |
| --- | --- | --- | --- |
| A RAW of a pair | `raw` | The sharpest (best quality) | `sharpest` |
| Not showing only a part of another | `whole_picture` | The most pixels, then bytes | `only_difference_is_size` |
| A Live Photo, with its video | `has_video` | The first imported | `imported_first` |
| The best quality | `most_detail` | | |
| The most of capture time, camera and position | `has_details` | | |
| The most pixels, then bytes | `only_difference_is_size` | | |
| The first imported | `imported_first` | | |

The reason given is the step that left one photo. One case differs: when that step is the size or
the import and the largest photo of the group was already passed over, the reason is the step that
passed it over. "Alike, but larger" would be wrong beside a larger photo.

## The thread

`serve` runs one thread named `similar` (`crates/fotela/src/similar/worker.rs`). It writes only
under `derived/` and does not write through the writer thread. Each turn it reads the settings,
brings each library up to the index, publishes what it knows and does at most one part of one
photo. The routes read what was published, so they do not wait for the work.

The settings are `on`, `speed` and `external` (include external libraries), kept in the key
`similar` of [search's](search.md#the-settings-file-is-shared) `settings.json`.

| Speed | Threads for steps 2 and 3 | Rest |
| --- | --- | --- |
| `paused` | | no photo is looked at |
| `low` (default) | 2 | after each photo, as long as it took |
| `normal` | half the cores | none |
| `full` | every core | none |

A fingerprint and a quality measure use one thread at every speed. Like the faces and search
workers it waits until no request is being answered (`quiet::Requests`).

**What waits for what:**

- Fingerprints of all libraries come first. The newest photos go first. Photos without a kept
  thumbnail go last, and theirs is made only while as much space is free as uploads keep free
  (`guest_floor_bytes`, 10 GB).
- Comparing (steps 2 and 3) waits until search has no vector on its way, in any library. With
  [photo workers](workers.md) it waits only for the library's own.
- Measuring the photos of groups does not wait for vectors. So plain copies are listed while search
  still indexes.
- Comparing and measuring take turns, a photo each. So groups are listed early, and the count of
  photos compared goes on. What is left to measure after that is counted as the step `measuring`.
- The time left goes by the pace of each step. It is left out while a step that has photos left was
  not timed yet: 20 photos for fingerprints and for comparing, 3 for measuring.
- While faces are being looked for on this computer, comparing and measuring wait, unless the speed
  is `full`.
- A running backup and a [look only](operator-channel.md) server stop all of it.

It reads the index again at most every 2 s, or at once when woken. It is woken when a person
records something or changes these settings. A list request waits up to 2 s for the groups to be
made again after that. Groups are made again no sooner than twice as long as the last time took,
unless woken. While it works it publishes at most every half second, and at once when something
else changed. A library rests for a minute after three errors with no photo finished between, or at
once when it cannot be read.

**The states** of a library (`state.rs`):

| `state` | When |
| --- | --- |
| `off` | Turned off, or an external library while `external` is off (`external_left_out`) |
| `looking` | Work is left. `step` is `fingerprints`, `comparing` or `measuring`, with `seconds_left` once it can be told |
| `paused` | Work is left and the speed is `paused` |
| `waiting` | Work is held. `waiting.reason` is `search_indexing`, `faces`, `backup`, `look_only` or `disk_full` |
| `done` | Nothing is left |

`limited` says why some photos only get plain comparing: `search_off`, `search_paused`,
`search_waiting`, `search_passed_over` or `model_unmeasured`. Turning the looking off keeps the
entries under `derived/`.

## Keeping

`POST /api/v1/libraries/{slug}/similar/keep` settles up to 200 groups. Each says what to `keep` and
what to `trash`, whether to `merge`, and the `decided` number it was shown. `Instance::similar_keep`
checks each group and submits all operations in one `submit_group`. A refused group does not stop
the others. A group is refused when a photo is gone, in the trash, waiting or named twice, when
nothing is kept, or when somebody decided about two of its photos since (`decided`).

The operations of one group are recorded in this order:

1. What the kept photo gains from the trashed ones. Only with `merge` and exactly one photo kept:
   albums, tags, favourite, the higher rating, and a title, description, capture time or position
   that it lacks and that the trashed ones agree on.
2. `asset.distinct`, when two or more are kept and no decision has exactly these photos. It says
   they were seen together and are all to stay, so they are not asked about again.
3. `asset.trash`.

The trashing is last, so a crash can cost the trashing and never the gains. The group's `op_id` is
on its last operation, so a repeated request is answered as done. A group is usually one append,
but one that crosses a journal segment is more
([serve writes](serve-writes.md)). What a kill leaves, for one photo kept with `merge`
(the last tests of `crates/fotela/tests/crash.rs`):

- before the append: nothing is recorded;
- after the append: all of it;
- between two appends, or with a torn last line: gains without the trashing. No photo is trashed
  whose gains were lost. The same request again finishes the group and records nothing twice.

A group that keeps two or more and trashes some can be cut between its `asset.distinct` and its
`asset.trash`. The same request is then refused, because the decision is newer than `decided`.
Nothing is trashed, and the group is listed again as `kept_before`. This is read from the code;
no test kills there.

The formats of `asset.distinct` are in [the on-disk format](../reference/on-disk-format.md), its
index tables in [the index](index.md).

## Clearing

`GET /api/v1/libraries/{slug}/similar/kept` lists the groups kept together, the newest first.
Decisions with exactly the same photos are one entry.
`POST /api/v1/libraries/{slug}/similar/kept/clear`, with `ids` or `all`, records
`asset.distinct` with `value` false for each of their decisions. Those photos can then be listed again. It restores
nothing from the trash.

## The routes

| Route | Who | What it does |
| --- | --- | --- |
| `GET`, `POST /api/admin/similar` | an administrator, from the page | The settings and each library's state; changes them |
| `GET /api/v1/libraries/{slug}/similar` | a writer | A page of groups (`kind`, `only`, `after`, `limit`) |
| `GET /api/v1/libraries/{slug}/similar/state` | a writer | The state |
| `POST /api/v1/libraries/{slug}/similar/keep` | a writer | Settles groups |
| `GET /api/v1/libraries/{slug}/similar/kept` | a writer | The kept groups |
| `POST /api/v1/libraries/{slug}/similar/kept/clear` | a writer | Clears them |

The list is checked against the index before it is counted, because what was published can be
older. The page is in `web/src/similar/` and `web/src/screens/Duplicates.tsx`
([the web page](web-page.md)).

## Where the limits come from

A trial on 905 photos on 2026-12-30, with scripts in Python and OpenCV:

- **Fingerprint**, at 20 of 256 bits: it found every half-size recompressed copy, and 1% of copies
  cropped by a tenth on each side. There was no false pair among 204,994 pairs taken more than 10
  minutes apart.
- **Lining up**, at 256 px with a match of 0.98: it found all copies cropped by 5% and 10% a side,
  with borders or turned by 5 degrees, 99% at 15% and 74% at 25%. There was 1 false pair among the
  400 different pairs most alike.
- **Vectors:** of the originals of crops of 25% a side, 97% were among the 20 nearest. The worst was
  21st. The code takes 50.

905 photos say little about 100,000. Speed was not measured in Rust.

The finished code was run on the same 905 photos with the 8-bit model: 89 groups of copies (138 pairs)
and 149 groups of similar shots. 475 pairs taken within 60 s pass the 0.92, and 374 of them are in one
group. Most of the others are split between groups, because a shot is held against the first of its
group alone. Whether a person agrees with those groups was not checked.

## What it misses

- **Heavy crops.** Of crops of 25% a side about one in four did not line up in the trial.
- **Copies whose time an app wrote anew.** A new time 1 to 60 s from the old one makes them two
  shots. So does a later one from the same camera that is not a whole number of quarter hours off.
- **Two different pages of text** can be taken for one.
- Crops and borders of a photo that has no vector, and mirrored crops.
- A RAW whose JPEG has another name, or that records no camera or time.
- **Which of several RAW shots is the sharpest.** A DNG is not measured, and the group says so. In
  the run above that was so in 53 of the 149 groups.
- A photo that comes back while the looking is off, or before the worker first reads the library,
  is not compared with photos looked at while it was away.
- Videos, and copies in two libraries.

## Tests

The pictures are drawn by the tests. There are no speed or accuracy tests.

- The steps have unit tests in `crates/fotela-media/src/similar/`, the rules and the choices in
  `crates/fotela-core/src/similar/`.
- `crates/fotela-core/tests/similar.rs` finds groups in a library, with vectors put in by hand.
  `similar_keep.rs` beside it holds what keeping records and refuses.
- `crates/fotela/tests/similar_work.rs`, `similar_decide.rs` and `similar_kept.rs` run the real
  program. `crash.rs` kills it while a group is kept.

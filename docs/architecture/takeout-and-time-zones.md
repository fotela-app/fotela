---
title: Takeout metadata and time zones
status: current
last_reviewed: 2026-12-22
applies_to: [crates/fotela-core/src/takeout/, crates/fotela-sources/src/takeout/, crates/fotela-core/src/time_zone.rs]
---

# Takeout metadata and time zones

`fotela-sources/src/takeout/` reads Google Takeout's JSON files (`pair.rs`: which `.json` belongs to which file; `sidecar.rs`: the fields). `fotela-core/src/takeout/` uses them to fill in only what an asset lacks, through journal ops with actor `takeout`: a capture time for an undated asset (stored as UTC with offset 0 and tagged `time zone unknown`, plus `date near upload` when it is within 24 h of the upload time; a taken time equal to the upload time is skipped), description, GPS, favourite. Media files match assets by imported name and size, then content hash. `fotela-core/src/time_zone.rs` turns tagged UTC times into local times with `jiff`'s bundled tz database (never the system's). Both commands are dry runs unless `--apply`.

Which to use: `fotela takeout` fills in what photos already in the library lack, while [moving in](import-sources.md#google-takeout) (`fotela migrate --from takeout`) brings the photos and albums as well.

## 20. Filling in metadata from Takeout, and time zones

OpenSpec change `takeout-metadata`. §15 said that photos without a date are a large share of a real library (227 of the acceptance library's 918), and that the time should be filled in from Takeout's JSON, written as operations in the journal, without changing paths. This section does that, plus description, place and favourite.

### 20.1 Two commands

- `fotela takeout <directory> --library <slug> [--apply] [--json]`: reads a Takeout export directory and fills in what the assets already in the library lack. **A dry run by default**; it writes only with `--apply`; it **never writes to `<directory>`**.
- `fotela time-zone <IANA time zone> --library <slug> [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--apply] [--json]`: changes the capture times that the previous command recorded in UTC into local times of a time zone. Also a dry run by default.

Both open the data directory as the writer (a dry run too, so that the dry run sees the state that `--apply` would see); while `serve` runs they exit with "directory in use". All changes go through existing journal operations, and §11 is untouched in every item: `field.set` (`captured`, `description`, `gps`), `favorite.set`, `tag.add`, `tag.remove`, with the actors `takeout` and `time-zone` respectively. Undoing is `field.clear`, `favorite.set false`, `tag.remove`.

### 20.2 How files are matched to assets, and JSON to files

- **Matching to assets**: first look in the index for the primary file by "name at import + size", and only when there is a candidate compute the content hash (BLAKE3); only the same hash counts as the same asset. A file whose name and size match nothing has its content not read, so most of a 97 GB Takeout need not be read. The video half of a Live Photo matches no primary file, and counts as "not in the library".
- **Matching to JSON** (within the same directory, tried in turn): `<name>.json`; `<name>.supplemental-metadata.json`; for a duplicate `<stem>(<k>).<extension>` use `<stem>.<extension>(<k>).json`, or the same with `.supplemental-metadata` before or after `(<k>)`; an `-edited` copy uses the original's JSON; last, a JSON found by its `title`. For that last rule, take the JSON's name without `.json` (and without `(<k>)` for a duplicate). It must be the file's name before the extension, or the first 30 characters or more of `<name>.supplemental-metadata`, or the name before the extension followed by the beginning of `.supplemental-metadata`. Its `title` must fit the file name: `_` in the file name may stand for a character that is no letter or digit, a title may have no extension, and a file name of 47 characters or more may be cut from a longer title with the same extension. Only one JSON may fit. An album's `metadata.json` never is one. An earlier, narrower form of these rules was measured on the user's Takeout on the Unraid: of 26,380 media files, 23,303 are `<name>.json`, 1,454 are duplicates, 100 are shortened names, 1,169 are `-edited` copies, and 354 have no JSON. The rules for newer names were not measured there.
- **The same picture appearing several times** (once in a year folder and once in an album folder): processed in byte order of the relative path, the first copy that has a JSON decides, and the later ones count as "already decided". A copy with no JSON, or whose JSON cannot be read, does not count as deciding, and a later copy can still decide.

### 20.3 What is recorded, and when

Only values the asset lacks are filled in; EXIF and values set by hand are never touched, and a favourite can only be turned on, never off:

| Field | When it is recorded |
|---|---|
| Capture time | The asset has no capture time at all, the JSON's `photoTakenTime` exists, is after 1970, and is not equal to `creationTime` (equal means it is the upload time; in the acceptance library none of the 384 photos with a camera date is equal, and among those with no date many are equal). Recorded as UTC with `offset_min` 0, and first given the tag `time zone unknown` (tag first, then write the time, so that an interruption never leaves a UTC time without the mark). One whose capture time differs from the upload time by less than 24 hours also gets `date near upload` (decided by the user on 2026-11-25: record it all the same, but mark it, so that they can be recognised together and cleared together) |
| Description | The JSON's `description` is not empty after trimming white space at both ends, and the asset has no description |
| Place | `geoData` is not 0,0 and is within range, and the asset has no place |
| Favourite | The JSON says `favorited: true`, and the asset is not yet a favourite |

**Why UTC is recorded, and no time zone is guessed** (decided by the user on 2026-11-25): `photoTakenTime` is a moment, and has no time zone; among the acceptance library's photos with a camera time, the EXIF local time is 6 hours behind Google's UTC for 203 and 4 hours behind for 180, which looks like one time zone with daylight saving time, and the camera itself never records an offset. Fixing one offset would make a part of the photos wrong. So UTC is honestly recorded and marked, and the person chooses the time zone.

**A hint for choosing the time zone**: the report lists, by month, the number of assets marked this time, and the most common difference, in the same month, among photos that have "both an EXIF time and a Google time" (only whole multiples of 15 minutes, no more than ±14 hours, which drops the camera in the acceptance library whose clock had been reset); when that month has no sample it borrows the nearest month, and says which month it borrowed. The hint is only a hint and changes nothing.

### 20.4 Converting time zones

`time-zone` handles assets that have the tag `time zone unknown`, a capture time with offset 0, and a UTC date within `--from`..`--to`: it takes the recorded time as a UTC moment, looks up this time zone's offset at that moment (so daylight saving time is applied on its own for each), writes `{"local": local time, "offset_min": offset}`, and then removes the tag. One whose offset is not 0 (someone changed it) is not touched, and counts as "changed since". If it is interrupted after changing the time and before removing the tag, the next run recognises it (the offset is exactly this time zone's offset at that moment) and only removes the tag. A time zone name that is not in the database is rejected with exit code 2 before anything is done.

The offset is kept in the record because it is known for certain. The rest of the photos in the library have no offset, and sorting treats their local time as UTC, so between a converted photo and a photo the camera recorded on the same day the order can differ by a few hours. This is accepted.

**Time zone data**: `jiff` 1 (Unlicense OR MIT), with only `std` and `tzdb-bundle-always` turned on; the IANA time zone database is compiled into the executable, the operating system's time zone files are not read and there is no network use, so the result is the same on every platform. `chrono-tz` was chosen first; RustSec marks it as unmaintained (RUSTSEC-2026-0555, all versions), `cargo deny` does not pass, and on 2026-11-25 the user chose `jiff` instead. Six new crates (`jiff`, `jiff-core`, `jiff-static`, `jiff-tzdb`, `portable-atomic`, `portable-atomic-util`), all with licences on the allow-list, so `deny.toml` needs no change. `jiff-tzdb` does not say which version of the IANA data it carries, so the report says only that the time zone data comes from the database compiled into fotela, and the version is that of that crate in `Cargo.lock`.

### 20.5 Verification

- Automatic tests cover the index queries, JSON parsing and pairing (a table of each rule, the 30-character boundary of a shortened name), `takeout` and `time-zone` end to end, and the command line (including refusal while `serve` runs, and the human-readable report line by line).
- The acceptance library (run on its APFS clone, the acceptance library itself untouched; the Takeout is `src1/`, with only 470 JSON files): of 958 media files, 957 matched assets, and 399 have no JSON; the counts of the dry run and of `--apply` are the same: capture time recorded for 42 (all within one day of the upload time, all given `date near upload`), 386 already had one, 130 had only the upload time; description 0 (no JSON has a description), place 0 new (55 already had one), favourite 0. The journal gained 126 records (42 for each of the two tags, 42 for capture time), the actor is `takeout` in all; running again records nothing. The file lists, sizes and modification times of `originals/`, `meta/<library>/assets` and `src1/` did not change, and `verify --full` has zero errors and zero warnings. All 42 fall in June 2014, a month with no sample, and the hint borrowed −04:00 from August 2018 (177 photos). These 42 are the time of one scan (within an hour, uploaded on the same day), not capture times, which is exactly what `date near upload` is meant to mark.
- `time-zone America/New_York --from 2014-06-01 --to 2014-06-30`: the dry run shows 42 to change; `--from 2014-07-01` changes none and 42 are out of range; after changing, all 42 are −240 (June is daylight saving time), the journal gained 42 `field.set` and 42 `tag.remove`; running again changes nothing; `verify --full` is still clean.

### 20.6 What was not done

The time zone can also be chosen in the page (`GET /api/time-zones`, and `GET`/`POST /api/libraries/{slug}/time-zone`; §22), not only with the command.

- By `fotela takeout`: importing files from Takeout, album membership, people, Google's `title` (which is the file name), guessing dates from file names.
- The full Takeout on the user's Unraid has not been run; only a sample of 470 JSON files, and for description, place and favourite not one was ever recorded on real data.

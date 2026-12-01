# Design

## Context

See proposal.md for why and for the measurements. What is there today:

- The journal already has every operation this needs: `field.set` with the fields `captured` (`{"local": "YYYY-MM-DDTHH:MM:SS", "offset_min": <-840..840, optional>}`), `description` (string) and `gps` (`{"lat", "lon"}`), `favorite.set`, `tag.add`, `tag.remove`. `fotela_index::apply_record` stores a `field.set` as the user layer (source 2), which outranks EXIF (source 1); `resolve_asset` recomputes the effective `captured_local`, `captured_offset` and `sort_ts`, so an asset given a capture time moves from the undated timeline to the dated one. `sort_ts` takes a local time without an offset as UTC (`LocalDateTime::sort_millis`).
- `Instance::submit(slug, op, op_id, actor)` appends one record and applies it; it needs the exclusive lock (`Instance::open`), so while `serve` runs these commands exit with "in use", as every writer does.
- The index's `asset` row holds the effective values (`captured_local`, `captured_offset`, `lat`, `description`, `favorite`); `asset_field` holds the layers; `blob` holds `original_name`, `size`, `content_hash` and `role` (`primary` for the main file, another role for a Live Photo's video); tags are `tag` + `asset_tag`, compared by a case-folded key.
- Content hashes are BLAKE3 of the whole file (`fotela-store/src/plain.rs`, `hash_file`); `blake3` is a dependency of `fotela-core`.
- Nothing reads Takeout today. `fotela import` imports a Takeout folder's media like any other folder and skips the `.json` files.

## Goals / Non-Goals

**Goals:**

- What a Takeout export knows ends up in the library through the journal, and never at the cost of something the asset already has.
- A run can be inspected before it writes, repeated without effect, and interrupted without harm.
- A capture time whose zone is unknown is recorded truthfully (as UTC) and visibly marked, so a person can settle it later.

**Non-Goals:**

- Importing files from Takeout (the existing `import` does that), albums, people.
- A web page for choosing zones (`serve` stays read-only; the next change).

## Decisions

**1. Two commands, both dry runs by default.** `fotela takeout <dir> --library <slug> [--apply] [--json]` and `fotela time-zone <zone> --library <slug> [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--apply] [--json]`. Without `--apply` they compute exactly what they would do and report it; with it they also submit the operations. Both open the data directory as a writer even in a dry run, so that a dry run answers about the same state an `--apply` right after it would see (and so that recovery has run). Rejected: one combined command (the zone step needs a person's decision in between).

**2. The Takeout folder is only read.** `<dir>` is walked recursively; nothing is written, renamed or created in it. Files whose name starts with `.` are ignored, as `import` does.

**3. A media file belongs to an asset by name and size, confirmed by content.** For every file in `<dir>` that is not a `.json`, the index is asked for assets of the library (not in the trash) with a blob whose `original_name` equals the file name and whose `size` equals the file size. Only when there is such a blob is the file hashed (BLAKE3, streamed), and it belongs to that asset only if the hash equals the blob's `content_hash`. A file that matches by name and size but not by hash is counted as "same name, different content". Only `primary` blobs count; a Live Photo's video and its sidecar are ignored. This hashes only what can possibly match, which matters for a 97 GB Takeout. Rejected: by name alone (thousands of `IMG_0001.jpg`), hashing everything (slow over a network share).

**4. Which sidecar belongs to a media file**, tried in this order within the media file's own directory, for a media file named `<name>` (the rest of the name after the last `.` is `<ext>`, the part before it `<stem>`):

1. `<name>.json`
2. `<name>.supplemental-metadata.json`
3. a duplicate `<stem>(<k>).<ext>` takes `<stem>.<ext>(<k>).json`, or `<stem>.<ext>.supplemental-metadata(<k>).json`
4. an edited copy `<stem>-edited.<ext>` takes the sidecar of `<stem>.<ext>` by rules 1–3
5. a shortened sidecar: a `.json` file in the directory whose name without `.json` is a prefix of `<name>` (or of `<name>.supplemental-metadata`), at least 30 characters long, and whose `title` field equals `<name>`; used only when exactly one file qualifies

Album folders' `metadata.json` is never a sidecar. These are the conventions measured on the user's Takeout (proposal); rule 5's `title` check keeps a prefix from pairing a file with someone else's sidecar.

**5. What is read from a sidecar.** `photoTakenTime.timestamp` and `creationTime.timestamp` (decimal seconds since the epoch, given as strings), `description` (string), `geoData.latitude` / `geoData.longitude` (numbers), `favorited` (boolean, absent when false), `title` (string, only for rule 5 of decision 4). Anything else is ignored. A sidecar that is not JSON or lacks a field is not an error: each missing field counts as "sidecar has none"; a file that does not parse counts as "unreadable sidecar".

**6. What is recorded, and when.** For each asset, decided once (decision 7):

| Field | Recorded when | Operation |
|---|---|---|
| capture time | the asset has no capture time at all (`captured_local` is null), and the sidecar's taken time exists, is after 1970, and differs from its `creationTime` `tag.add` `time zone unknown`, then `field.set captured {"local": <UTC wall time>, "offset_min": 0}` (in that order, decision 12) |
| description | the sidecar's, trimmed, is not empty, and the asset has none (null or empty) | `field.set description` with the trimmed text |
| place | the sidecar's latitude and longitude are not both 0, are within ±90 / ±180, and the asset has no place (`lat` is null) | `field.set gps {"lat", "lon"}` |
| favourite | the sidecar says `favorited: true` and the asset is not a favourite | `favorite.set` true |

A taken time within 24 hours of `creationTime` (but not equal to it) is still recorded, and the asset gets a second tag, `date near upload`, as well as `time zone unknown`: on the acceptance sample all 42 such times were undated scans whose taken time sat within one hour of their upload on the same day (a scanning or upload session), while 53 of the 384 camera-dated photos were also uploaded within a day of being taken, so closeness alone does not prove it is not a capture time (user, 2026-11-25: record it, marked so these can be told apart and cleared together). The tags are added before the time (decision 12). A taken time equal to `creationTime` is Google's upload time (it never happens on the 384 acceptance photos that have a camera date, and it does on 65 of the 86 undated ones): it is skipped and counted. Nothing the asset already has is replaced, and favourite is never turned off. The actor of every record is `takeout`. Rejected: overriding EXIF with Google's time (EXIF is what the camera said; Google's may be edited or guessed).

**7. One decision per asset.** The same photo is often in a Takeout several times (a year folder and album folders). Media files are processed in the byte order of their paths relative to `<dir>`; the first file that belongs to an asset and has a sidecar decides for it, and later files of the same asset are counted as "already decided". So the outcome does not depend on the order the file system lists files in.

**8. Capture time is recorded as UTC and flagged** (user, 2026-11-25). Google's time is an instant; the zone it was taken in is unknown, and a fixed or guessed offset would be wrong for part of a library (proposal). So the instant is recorded with `offset_min` 0 and the asset gets the tag `time zone unknown`. Until a zone is chosen the asset shows UTC wall-clock time and sorts by its true instant. Rejected (user's choice): inferring an offset from neighbouring photos; a fixed `--offset`.

**9. Hints for choosing zones.** The report suggests offsets: for every matched asset that has an EXIF capture time (an `asset_field` row of `captured` with source 1) and whose sidecar has a taken time that is not its upload time, the difference EXIF local − Google UTC in minutes is taken if it is a multiple of 15 and within ±14 h (the acceptance library has one camera with its clock reset, which this drops). For each month (`YYYY-MM` of the UTC time) that holds assets this run tags, the report gives the number tagged, and the most common difference of that month; when a month has none, that of the nearest month that has one, saying which month it came from. Hints never change anything; they help a person choose.

**10. `time-zone` converts flagged assets** (user, 2026-11-25). Assets of the library tagged `time zone unknown`, not in the trash, whose effective capture time has `offset_min` 0, and whose UTC date (`captured_local`'s date) is within `--from`..`--to` inclusive (either may be left out), are converted: the instant is `captured_local` read as UTC; the zone's offset at that instant is looked up in the IANA database; the new value is `{"local": <instant + offset>, "offset_min": <offset>}`, submitted as `field.set captured`, followed by `tag.remove` `time zone unknown`. An asset still tagged whose capture time no longer has offset 0 (a person changed it) is left alone and counted as "changed since". An unknown zone name is a usage error (exit 2) naming the zone. The actor is `time-zone`. The offset is kept in the record because it is known; the rest of the library has no offsets and sorts its local times as UTC, so a converted photo can sort a few hours away from camera-dated photos of the same day. That is accepted.

**11. The zone database is `jiff`'s bundled copy** (`jiff` 1, Unlicense OR MIT, default features off, features `std` and `tzdb-bundle-always`; user, 2026-11-25). Zones are looked up with `jiff::tz::TimeZoneDatabase::bundled().get(name)` (case-insensitive), never from the operating system, so the same input gives the same answer on every platform, and nothing is downloaded (zero outbound connections is a stated promise). `jiff-tzdb` does not expose which IANA release it holds, so the report says the zones came from the database compiled into fotela (`jiff-tzdb`), and the version of that crate is the record of it in `Cargo.lock`. Rejected: `chrono-tz`, the first choice, which RustSec flags as unmaintained (RUSTSEC-2026-0555) and `cargo deny` refuses.

**12. Applying, interrupting, repeating.** Operations are submitted one at a time in the order of decision 6 per asset, assets in the order of decision 7. Each `submit` is durable on its own, so an interrupted `--apply` leaves a prefix applied; the next run recomputes from the library's state and does only what is left, because every rule in decision 6 checks the current value first. The tag is added before the capture time so that no interruption can leave a UTC time without its flag: an asset tagged but still undated simply gets its time on the next run (adding a tag it already has changes nothing). For `time-zone` the capture time is converted before the tag is removed; an asset left converted but still tagged is recognised on the next run (its offset is the zone's offset at its instant) and only loses its tag. A second run of either command finds nothing to do.

**13. Reports.** Human text by default, the same content as one JSON object with `--json`. `takeout`: media files seen; matched to an asset; not in the library; same name, different content; already decided; no sidecar; unreadable sidecar; and per field (capture time, description, place, favourite): recorded (or "to record" in a dry run), already had a value, sidecar has none, and for capture time also "upload time, skipped"; then the hints of decision 9. `time-zone`: the zone and tz database version, converted (or "to convert"), outside the date range, changed since. Exit codes as everywhere: 0 when the command ran (whatever it found), 2 for usage and environment.

**13a. Where the code lives.** Reading `<dir>` and its sidecars is not reading the data directory, so it may live in `fotela-core` (`src/takeout.rs` with the pure parts — sidecar parsing and pairing — unit-tested in place); the index is asked only through new read-only queries in `fotela-index/src/query.rs`; operations go through `Instance::submit`, so live index, startup replay and rebuild stay equal (the `equivalence` test).

## Risks / Trade-offs

- [A sidecar is paired with the wrong file] → rules are tried in a fixed order, rule 5 requires the sidecar's own `title` to name the file, and the match to an asset is by content hash, not name.
- [Google's taken time is wrong for a file] → only used for assets with no date at all, never over EXIF; undoing is `field.clear captured`; the tag marks every such asset.
- [UTC shown until a zone is chosen] → visible by the tag; the report's hints say which zone each month probably was.
- [Converted photos sort by instant, camera photos by wall clock] → decision 10; a few hours on the same day.
- [Hashing large files over a network share is slow] → only name-and-size matches are hashed.
- [Several thousand journal records from one run] → one per field set; the journal is built for this, and a rebuild replays them.
- [The tz database ages] → updating `jiff-tzdb` updates it; already converted assets keep their recorded offset.

## Open Questions

None.

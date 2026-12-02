# Proposal

## Why

About a quarter of the acceptance library has no capture date (227 of 918 assets), and a Google Takeout export knows things about each file that the file itself does not: the time Google recorded, a caption, a place, whether it was a favourite. design.md section 15 and HANDOFF.md ("give undated photos a time") already name the way in: read the Takeout sidecars and record what they say as journal operations, so no path changes.

Measured on 2026-11-25:

- The full Takeout on the user's Unraid (read-only, names only): 26,380 media files and 24,913 per-file sidecars. 23,303 sidecars are named `<file>.json`, 1,454 belong to duplicates as `<base>.<ext>(<n>).json`, 100 have a shortened name, and 1,169 media files are `-edited` copies that share the original's sidecar; 354 media files have none.
- The acceptance copy (`src1/`) holds only 470 of those sidecars. 86 of its 227 undated assets have one; in 65 of them `photoTakenTime` equals `creationTime`, which never happens on the 384 dated photos that have both, so it is Google's upload time and not a capture time.
- `photoTakenTime` is UTC. On the dated photos, EXIF local time minus Google's UTC is −6 h (203) or −4 h (180): a zone with daylight saving. The cameras record no offset, so a Google time cannot be turned into a local time without knowing the zone.

## What Changes

- **`fotela takeout <dir> --library <slug>`**: a new command that reads a Takeout folder (never writes to it), finds which of its media files are already in the library (name and size, then content hash), reads each one's sidecar, and records what the asset does not have yet:
  - **capture time**, for an asset with no capture time at all, when the sidecar's taken time is not its upload time: recorded as UTC (`offset_min` 0), and the asset is tagged `time zone unknown` — and also `date near upload` when the taken time is within 24 hours of the upload time (on the acceptance sample these were all scanning sessions; user, 2026-11-25);
  - **description**, when the sidecar has a non-empty one and the asset has none;
  - **place**, from `geoData`, when it is not 0,0 and the asset has none;
  - **favourite**, when the sidecar says favourited and the asset is not.
  It is a dry run unless `--apply` is given, and its report counts every outcome and suggests, per month, the UTC offset that photos with both an EXIF and a Google time show.
- **`fotela time-zone <zone> --library <slug> [--from <date>] [--to <date>]`**: for assets tagged `time zone unknown` whose UTC date is in the range, records the local time in the IANA zone `<zone>` with the offset in force at that instant, and removes the tag. Dry run unless `--apply`.
- Everything goes through existing journal operations (`field.set` of `captured`, `description` and `gps`, `favorite.set`, `tag.add`, `tag.remove`) with the actors `takeout` and `time-zone`. Nothing in design.md section 11 changes; no path, sidecar or journal format changes. Undoing is `field.clear` / `favorite.set false` / `tag.remove`.
- A new dependency, `jiff` 1 (Unlicense OR MIT), with the IANA time-zone database compiled into the executable (`tzdb-bundle-always`): nothing is downloaded and no system zone files are read, so every platform gives the same answer. The user first approved `chrono-tz`; it turned out to be flagged unmaintained (RUSTSEC-2026-0555, all versions) and `cargo deny` refused it, so the user chose `jiff` on 2026-11-25. It adds six crates, all under licences already allowed, and `cargo deny` passes without an exception.

Out of scope:

- Choosing zones in the web page. `serve` stays read-only; a picker there is the next change (user, 2026-11-25).
- Importing files from Takeout, album membership, people, Google's `title` (it is the file name), dates parsed from file names.
- Overriding anything an asset already has: EXIF and anything a person set win over Takeout.

## Capabilities

### New Capabilities

- `takeout`: reading per-file metadata from a Takeout export into a library.
- `time-zone`: turning UTC capture times into local times by a chosen zone.

## Impact

- `crates/fotela-index/src/query.rs`: read-only queries for the command (assets by original name and size, an asset's current values, tagged assets).
- `crates/fotela-core`: a `takeout` module (sidecar parsing, pairing media with sidecars, planning, applying) and a `time_zone` module.
- `crates/fotela/src/main.rs`: two commands with `--json`.
- `Cargo.toml`, `crates/fotela-core/Cargo.toml`, `Cargo.lock`: `jiff` (no `deny.toml` change).
- Docs: design.md (a new section), HANDOFF.md, plan (P1b's Takeout line), CLAUDE.md.

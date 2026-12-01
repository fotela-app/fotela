# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Nothing here is approved for implementation: `/team-build import-apple-photos` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

D10's third source: a macOS Photos library. Apple has no export API; plan 3.13 says scan `Photos Library.photoslibrary/originals/` and optionally read `database/Photos.sqlite` for albums and favourites, best effort (risk 9: the database is undocumented and changes with each macOS).

## What Changes

- `fotela import-photos-library <path> --library <slug> [--apply]` (macOS only): imports the files under `originals/` through the normal pipeline; the library bundle is only read.
- Optionally reads albums, favourites and titles from `Photos.sqlite` opened read-only on a copy; any failure there degrades to "files only" and says so.
- Other systems: no adapter; the documented path is to download with the iCloud client and use `fotela import`.

Out of scope:

- iCloud itself (no API).
- Faces and people from Photos.
- Edits (only originals are imported).
- Any guarantee across macOS versions for the database half.

design.md section 11 (the frozen on-disk format): not touched.

Needs the user's decision before it is built (standing rules it comes near):

- Reading the user's real Photos library: private data, same rules as the acceptance library (counts only, nothing brought into a conversation).

## Capabilities

### New Capabilities

- `apple-photos-import`: reading a macOS Photos library into fotela without changing it.

## Impact

- `fotela-core/src/apple_photos/` (cfg macOS for the database half).
- `crates/fotela/src/main.rs`: the command.
- A synthetic bundle fixture in `testkit`.

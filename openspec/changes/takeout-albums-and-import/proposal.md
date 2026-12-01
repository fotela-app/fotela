# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Nothing here is approved for implementation: `/team-build takeout-albums-and-import` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

`fotela takeout` fills per-file metadata for assets already imported (design 20). Left undone (design 20.6, plan 3.13): album membership, importing straight from the export, and a run on the full Takeout, where description, place and favourite have never been recorded from real data. Plan P1b's criterion: after a Takeout import, timestamps and album membership are right.

## What Changes

- Albums: a Takeout album folder (one with an album `metadata.json`) becomes a fotela album with the assets whose files are in it, matched by content as today.
- `fotela takeout <dir> --import`: files of the export not yet in the library are imported through the normal pipeline first, then the metadata pass runs; `-edited` copies are imported as their own assets or skipped by a flag.
- Reading the export from its zip parts without unpacking is considered and decided in phase 2.
- A staged run on the full export: a few hundred files first, dates spot-checked, then the rest, as HANDOFF requires for a new source.

Out of scope:

- People and faces from Takeout.
- Dates guessed from file names.
- Importing the user's whole 97 GB Takeout as part of development (the user said not to; the full run is theirs to start).

design.md section 11 (the frozen on-disk format): not touched. Albums use `album.create` / `album.add`; imports use the pipeline.

Needs the user's decision before it is built (standing rules it comes near):

- Running anything against the full Takeout on the Unraid: it is read-only and must not be imported wholesale without the user saying so.

## Capabilities

### Modified Capabilities

- `takeout`: albums from the export, and importing files the library does not have yet.

## Impact

- `fotela-core/src/takeout/`: album folders, `--import`.
- `crates/fotela/src/main.rs`: flags.
- design 20; plan 3.13.

# Design

## Context

`takeout/pair.rs` pairs media with sidecars by five naming rules and ignores album `metadata.json`; `takeout/` plans one decision per asset in path order. The export on the Unraid has 26,380 media files, 1,169 of them `-edited` copies.

## Goals / Non-Goals

**Goals:**

- Album membership survives leaving Google Photos.
- One command takes an export from nothing to a dated, captioned, albumed library.

**Non-Goals:**

- People and faces from Takeout.
- Dates guessed from file names.
- Importing the user's whole 97 GB Takeout as part of development (the user said not to; the full run is theirs to start).

## Decisions

**1. Membership by content**, as files are matched today, so duplicates across folders collapse.

**2. Import first, metadata second**, each idempotent on its own.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- Which folders are albums: the presence of an album `metadata.json`, or everything that is not a year folder?
- Are `-edited` copies wanted as assets?
- Zip parts directly, or unpacked folders only?

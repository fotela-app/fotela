# Design

## Context

The import pipeline pairs Live Photos only within one import by name stem; a Photos library names originals by UUID, with the pairing recorded in the database. `rusqlite` is already a dependency of the index.

## Goals / Non-Goals

**Goals:**

- Files always; albums when the database cooperates.
- No dependency on the database for correctness.

**Non-Goals:**

- iCloud itself (no API).
- Faces and people from Photos.
- Edits (only originals are imported).
- Any guarantee across macOS versions for the database half.

## Decisions

**1. The database is opened on a copy, read-only**, so Photos running at the same time is neither disturbed nor trusted.

**2. Schema knowledge is one small module with a version check**, failing closed.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- Which macOS versions' schema to support first (the user's).
- Is this source needed at all, given Immich and Takeout cover the user's history? It could be dropped.

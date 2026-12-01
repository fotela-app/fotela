# Design

## Context

`fotela import` takes files from a folder; `takeout/` shows the pattern for filling metadata through journal operations with a named actor, dry run by default, decided once per asset, idempotent. Album operations (`album.create`, `album.add`, ...) exist in the protocol; there is no people operation (design 5.3 leaves them to P4).

## Goals / Non-Goals

**Goals:**

- Plan P1b's criterion on the user's own Immich.
- The adapter produces "file + facts + what a person gave" (design 10), nothing Immich-shaped above it.

**Non-Goals:**

- Writing anything to Immich; two-way sync.
- Reading Immich's database or folder.
- Face boxes becoming fotela faces (P4; names are kept as tags on the asset until then, plan 3.13).
- Immich's own ML results, shared links, users.

## Decisions

**1. API only**, written against v3.0.0 as the floor (user, 2026-11-27), with a version check at start; written in the README.

**2. Downloads go through the import pipeline**, staged like any file, so a crash mid-download is the import's crash case.

**3. User data wins the same way as Takeout**: fill only what is missing.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- What a newer server whose endpoints answer in a different shape should do: stop before importing anything (recommended), or skip what it cannot read. (The version itself is settled: v3.0.0 and up.)
- The form of the tag a name is kept as before faces exist (plan 3.13 says a people tag on the asset), so that P4 can find them again.
- Immich's stacks, archived and trashed assets: import, skip or tag?
- Live Photos: Immich links the video as a second asset; map to fotela's multi-blob asset (after `merge-assets`)?

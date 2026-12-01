# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Nothing here is approved for implementation: `/team-build web-organise` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

Plan P2: multi-select, batch operations, albums, mobile first; criterion: organising 5,000 assets in a batch without stalls or double submissions. After `serve-write-ops` the server can record operations but the page can only set time zones.

## What Changes

- Selection in the grid: click, shift-range, a whole month, touch long-press; a selection bar with the count.
- Batch operations on a selection: favourite, tag add and remove, add to and remove from album, trash, set capture time or place; each asset's operation carries its own `op_id` so a retry repeats nothing.
- Albums: list, create, rename, delete, an album's own timeline; tags: a tag's timeline; a favourites view.
- One asset's details: title, description, capture time, place, with edit.
- A batch write route so 5,000 operations are one request and one grouped flush sequence, with progress and a clear partial-failure report.

Out of scope:

- Rules and the review queue (`web-review-queue`).
- Upload.
- Sharing.
- Undo beyond what the inverse operation gives.

Moved out on 2026-11-30 (plan D21, `share-albums`): the album **read** paths (list, one album, cover), the rules for who may change an album when a library has several writers, and deleting another person's asset. This change may assume those routes exist; it does not build them.

design.md section 11 (the frozen on-disk format): not touched. Only existing operations.

## Capabilities

### New Capabilities

- `organising`: how a person selects assets in the page and changes many at once.

## Impact

- `crates/fotela/src/web/`, `serve.rs`: batch route, album and tag queries.
- `fotela-index/src/query.rs`: album, tag, favourite timelines.
- Tests against the real binary; a headless walk.

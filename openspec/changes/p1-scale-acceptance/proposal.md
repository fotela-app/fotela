# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Nothing here is approved for implementation: `/team-build p1-scale-acceptance` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

Plan P1's criteria are numbers nobody has measured: first screen under 300 ms at 100,000 assets, a cached thumbnail under 20 ms, concurrent writes under load (risk 5: SQLite untested at this size with several writers). HANDOFF: a page at 100,000 assets has never been tried. P0's own criterion, 10,000 real photos, was met with 918, and whether to waive it is the user's open decision.

## What Changes

- A synthetic-library generator (100,000 assets with realistic date spread, tags, albums; tiny valid images) under `fotela-core/examples/` or `testkit`.
- A repeatable measurement, not run by default: timeline first page and deep pages, thumbnail cache hit, 16 concurrent writers through the write route with readers running, start-up on a large index.
- Fixes for what misses its number, each as a small follow-up inside this change (index, query plan, connection pool), with before and after.
- The numbers and the machine recorded in design.md.

Out of scope:

- Grid virtualisation in the page (`web-virtualized-timeline`).
- Moving off SQLite (risk 5 says only if the single writer and batching fail, and then D13 reopens).
- Real-photo acceptance at 10,000 (the user's decision; a separate card).

design.md section 11 (the frozen on-disk format): not touched.

## Capabilities

### New Capabilities

- `performance`: the speed fotela promises at the size of a family's library.

## Impact

- `fotela-core/examples/` or `fotela-core/src/testkit`: generator.
- `crates/fotela/tests/` (ignored by default) or an example: the measurements.
- `fotela-index/src/query.rs`: whatever the numbers require.
- design.md: a results table.

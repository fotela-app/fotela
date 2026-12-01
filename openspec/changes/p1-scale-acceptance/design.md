# Design

## Context

Timeline pagination is by `(sort_ts, asset_id)` cursor over the `asset_timeline` index; the page loads 240 items at a time. Rebuild at 100,000 + 100,000 takes 17.5 s. Concurrent writes do not exist until `serve-write-ops`.

## Goals / Non-Goals

**Goals:**

- P1's numeric criteria are measured and either met or explained.
- The measurement can be run again after any later change.

**Non-Goals:**

- Grid virtualisation in the page (`web-virtualized-timeline`).
- Moving off SQLite (risk 5 says only if the single writer and batching fail, and then D13 reopens).
- Real-photo acceptance at 10,000 (the user's decision; a separate card).

## Decisions

**1. Synthetic data for scale, real data for correctness.** Scale runs never touch the acceptance library.

**2. Reference machine is this Mac (arm64, release build)**; numbers are recorded with it, and Linux x86_64 is measured once in a container for comparison.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- Real library size and format mix (plan section 5): is 100,000 the right size to test?
- Is the reference machine the user's home server rather than this Mac?

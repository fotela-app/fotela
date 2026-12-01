# Design

## Context

Journal operations for all of this exist. After `serve-write-ops` there is one write route per operation with `op_id` idempotency and grouped flushes. The index has albums and tags tables; the page has no view of them.

## Goals / Non-Goals

**Goals:**

- Plan P2's criterion at 5,000.
- No operation is ever recorded twice by the page.

**Non-Goals:**

- Rules and the review queue (`web-review-queue`).
- Upload.
- Sharing.
- Undo beyond what the inverse operation gives.

## Decisions

**1. `op_id` is derived in the page from the batch id and the asset**, so any retry is idempotent without server state.

**2. The batch route applies in chunks through the same writer thread**, yielding between chunks.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- Does a batch need to be all-or-nothing? The journal has no transactions across records; recommendation: no.
- Which fields are editable in the first version.
- Keyboard model (plan mentions J/K for review; the grid's is open).

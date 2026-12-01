# Proposal

> Outcome (2026-11-27): measured, below the threshold, nothing built. This change corrects the docs and adds a `rebuild` capability that states what is true today. No file under `crates/` changes.

## Why

P0 left checkpoints out (design 0.1 item 6): rebuild replays every journal from the start, measured at 17.5 s for 100,000 assets plus 100,000 records. HANDOFF listed checkpoints as "if replay becomes slow". This change is a measurement first and code only if the measurement says so; design 13.2 step 2 still mentioned loading a checkpoint that does not exist.

## What Changes

- Measured full rebuild at 100,000 and 1,000,000 journal records (100,000 assets) with the existing `bench` example: 17.28 s and 28.09 s.
- The threshold, set by the user on 2026-11-27, is design 8.2's "rebuild under one minute". Both runs are below it, so no checkpoint code is written.
- design 0.1, 5.4, 8.2, 13.2, 15 and 23.5 and `HANDOFF.md` carry the numbers and the decision, and no longer describe a checkpoint as existing or as planned without a condition. Checkpoints are reconsidered when a rebuild takes over one minute; they would then be a cache under `db/` or `derived/` (index state at a sealed segment boundary, keyed by the segment chain's hash), never truth.

Out of scope:

- Any checkpoint code.
- Any change to journal segments or records.
- Compacting or rewriting the journal.

design.md section 11 (the frozen on-disk format): not touched.

## Capabilities

### New Capabilities

- `rebuild`: how the index comes back from the truth files.

## Impact

- Docs only: `docs/design.md`, `HANDOFF.md`. `photo-library-plan.md` never named checkpoints and is unchanged.
- No code, no test and no `bench.rs` change: the existing bench already takes the two sizes as arguments.

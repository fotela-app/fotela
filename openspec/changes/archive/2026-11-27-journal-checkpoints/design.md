# Design

## Context

`rebuild` (design 8.2) enumerates sidecars, then replays each library's journal through `apply_record`. Segments are sealed and chained by hash. The bench example exists: `cargo run --release -p fotela-core --example bench -- rebuild 100000 100000`.

## Goals / Non-Goals

**Goals:**

- Know, with numbers, whether checkpoints are needed.

**Non-Goals:**

- Any change to journal segments or records.
- Compacting or rewriting the journal.

## The measurement (2026-11-27, M-series Mac, release build)

`cargo run --release -p fotela-core --example bench -- rebuild <assets> <records>`:

| Assets | Journal records | Rebuild |
| --- | --- | --- |
| 100,000 | 100,001 | 17.28 s |
| 100,000 | 1,000,001 | 28.09 s |

A record costs about 12 µs to replay and the 100,000 sidecars about 16 s. At a million records the journal is under half the rebuild, and a checkpoint could save at most that part. Both runs ended with "rebuilt index equals the live index".

## Decisions

**1. Measure first.** The reason P0 gave for leaving checkpoints out (a second ingest path is a risk to "live index equals rebuilt index") still holds, so code needs a number that forces it.

**2. The threshold is one minute, and checkpoints are not built** (the user, 2026-11-27). One minute is the rebuild target design 8.2 already states. Both measurements are below it.

**3. Start-up replay was not benchmarked.** `Instance::open` replays from `applied_seq + 1`, and `submit_group` applies a group to the index inside a transaction that it commits only after the journal append. What is unapplied at start is what one crash left: one group. A missing or out-of-version index is a full rebuild, which is the number above.

**4. If a rebuild ever takes over one minute, checkpoints are reconsidered, as a cache and never truth**: under `db/` or `derived/`, validated by the segment chain hash, and deleting them only costs time. Nothing is stored in `meta/`.

**5. The spec delta states what is true and tested today**, not checkpoints: no main spec had a general statement that a rebuild replays from the first record and equals the live index (only scoped ones in `write-api`, `merge` and `external-library`).

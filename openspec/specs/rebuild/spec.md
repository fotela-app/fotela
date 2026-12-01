# rebuild Specification

## Purpose

How the index comes back from the truth files: the sidecars and the journals, replayed from the first record.

## Requirements

### Requirement: A rebuild replays every journal from its first record
`fotela rebuild`, and the rebuild a missing or out-of-version index causes at start, SHALL build the index from the sidecars and then replay each library's journal from its first record. No saved index state SHALL shorten the replay.

#### Scenario: The index is deleted
- **WHEN** `db/index.db` is removed and the data directory is opened
- **THEN** the index is rebuilt from the sidecars and every journal record, and holds what it held before

### Requirement: A rebuilt index equals the live index
After any sequence of imports, operations, purges and merges, an index rebuilt from the truth files SHALL have the same canonical dump as the index that was updated live, and rebuilding twice SHALL give the same dump.

#### Scenario: Random histories
- **WHEN** the `equivalence` test (`live_index_equals_rebuilt_index`) runs random operation sequences and rebuilds after them
- **THEN** the live dump equals the rebuilt dump, and a second rebuild equals the first

#### Scenario: A large library
- **WHEN** the `bench` example rebuilds 100,000 assets with 1,000,000 journal records
- **THEN** it ends with "rebuilt index equals the live index"

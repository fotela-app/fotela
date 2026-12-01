# Tasks

The number after an item is its brief, then its tier. Briefs are in `briefs/`.

## 1. Foundations

- [x] 1.1 `fotela-protocol`: the run document and its golden test. **[01; leader: a new truth format]**
- [x] 1.2 `fotela-store`: `MetaStore::list_docs`, `DerivedStore::remove_derived` (every kind of one hash), in the conformance suite. **[02; sonnet]**
- [x] 1.3 `fotela-index`: pages of the trash, its count, what is older than a time, which of these hashes are trashed. **[03; sonnet]**

## 2. Core

- [x] 2.1 Reproduce the stopped writer and the failed open; leftovers instead of errors in `ops.rs` and `rebuild.rs`; thumbnails removed; crash cases. **[04; leader: purge and recovery]**
- [x] 2.2 `trash.rs`: trash, restore, list, plan, empty in jobs, run documents, retry of leftovers; `verify` names them. **[05; sonnet]**
- [x] 2.3 Restoring from `import` and uploads. **[06; leader: import write order]**
- [x] 2.4 `SCHEMA_VERSION` 6, the marker, restoring from watched folders, the delete switch. **[07; leader: schema, deletion outside the data directory]**

## 3. Command line and server

- [x] 3.1 The commands, with tests on the real binary and the failpoints of an emptying. **[08; sonnet]**
- [x] 3.2 Trash route, `?trash=1`, `trashed` counts, `has`, a known-hash upload through the writer; the pinned routes and answers. **[09; sonnet]**
- [x] 3.3 `serve --empty-trash`. **[10; sonnet]**

## 4. Page

- [x] 4.1 Shapes, queries, the viewer's button and undo. **[11; sonnet]**
- [x] 4.2 The trash screen, its addresses and entries. **[12; sonnet]**
- [x] 4.3 The walk: trash, undo, restore, a reader; widths, themes and the made-up language. **[13; sonnet]**

## 5. Review, docs and checks

- [x] 5.1 Security review: the routes, what a purge can reach, the retry of leftovers. **[14; leader]**
- [x] 5.2 Chinese docs: `docs/design.md` (a new section; 6.5, 26.9 and 30.5 corrected), `HANDOFF.md`, the plan's phase line, `CLAUDE.md` and `openspec/config.yaml` (the `serve` rule, commands, `SCHEMA_VERSION`). **[14; leader]**
- [x] 5.3 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, the `equivalence` and `follow` long runs, `cargo deny check`, the front end's checks and walk, `openspec validate trash-and-gc --strict`. **[14; leader]**

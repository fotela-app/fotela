# Tasks

Split into briefs on 2026-11-27 after the design review; the brief that covers an item is in brackets. `briefs/NN-*.md` is what gets built.

## 1. Format question first

- [x] 1.1 Answer the sidecar and locator questions from design.md and the protocol crate; stop for the user if v1 does not fit [leader] (answered 2026-11-27: v1 fits; see design.md)
- [x] 1.2 `external_root` in `library.json`, with byte-for-byte tests [brief 01, leader]

## 2. Store

- [x] 2.1 `ExternalStore` read side; conformance tests for the read-only half; write methods refuse [brief 02]
- [x] 2.2 `Stores`: a blob store per library; `capabilities` per library; the `by-id` sidecar key [brief 03]
- [x] 2.3 Index cache of what scan has hashed; `SCHEMA_VERSION` 3 [brief 04, leader]
- [x] 2.4 `Instance` and `Viewer` on `Stores`; creating an external library; `import` and `adopt-orphans` refuse it [brief 05, leader]

## 3. Scan

- [x] 3.1 First scan: per-file commit, continuing, offline refusal, purged content skipped; the folder-unchanged test (names, sizes, times, hashes before and after) [brief 06, leader]
- [x] 3.2 Rescan: moved, changed, vanished, back again [brief 07, leader]
- [x] 3.3 `library create --external`, `fotela scan` [brief 08]
- [x] 3.4 `verify` findings for external libraries [brief 09]
- [x] 3.5 Purge never deletes; rebuild without the folder [brief 10, leader]
- [x] 3.6 An asset tagged `original missing` serves no original [brief 11]
- [x] 3.7 Scan killed at each failpoint heals [brief 12, leader]

## 4. Docs and checks

- [x] 4.1 Chinese docs: `docs/design.md` (a new section; 4.2's "NFC" line; 4.3's `capabilities`; 8.2's "every table is dumped"), `HANDOFF.md`, the plan's phase line, `CLAUDE.md` where commands or rules change [leader]
- [x] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, the long `equivalence` run, `cargo deny check`, `openspec validate external-libraries --strict` [leader]

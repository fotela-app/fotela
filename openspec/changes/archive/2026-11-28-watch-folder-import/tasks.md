# Tasks

Briefs are in `briefs/`; the tier beside each item is a copy of its card's tag.

## 1. Foundations

- [x] 1.1 `notify` 8.2 in the workspace; `deny.toml`: ISC exception for `inotify` and `inotify-sys`; `cargo deny check` passes [brief 01, leader]
- [x] 1.2 Index table `watch_seen` with its read, write and forget functions; `SCHEMA_VERSION` 4; outside the canonical dump [brief 01, leader]
- [x] 1.3 `Instance::import_units`: chosen units in, per-file outcome and hash out; `Instance::import` unchanged in behaviour [brief 01, leader]
- [x] 1.4 Tuning: `watch_settle`, `watch_scan_every`, `watch_batch_files`, settable through `FOTELA_DEBUG_TUNING` [brief 01, leader]

## 2. Watcher

- [x] 2.1 `watch.json`: add, list, remove, with the refusals; tests for each refusal [brief 03, sonnet]
- [x] 2.2 The stability rule as a step function: two looks, units, ignored names; tests with a fake clock for files that grow, vanish, are renamed, and carry old modification times [brief 04, sonnet]
- [x] 2.3 Import a batch of stable units and record `watch_seen`; offline folder; tests that the folder is byte for byte as before [brief 05, sonnet]
- [x] 2.4 Delete after import with read-back verification; failpoint `watch.before_delete`; tests for each reason a file stays [brief 02, leader; called from brief 05]
- [x] 2.5 The runner thread: `notify` as a hint, periodic scan, batches through `Writer::run`; tests that a vanished folder does not stop the writer [brief 06, sonnet]

## 3. Commands and server

- [x] 3.1 `fotela watch add|list|remove|run [--once]`, with `--json` [brief 07, haiku]
- [x] 3.2 `serve` starts the watcher; `GET /api/watch` [brief 08, sonnet]
- [x] 3.3 The 1000-file test against the real binary, with a Live Photo pair and a kill in the middle; the crash test for delete-after-import [brief 09, sonnet]

## 4. Docs and checks

- [x] 4.1 Chinese docs: `docs/design.md` (a new section, and the stale lines this change makes wrong), `HANDOFF.md`, the plan's phase line; `CLAUDE.md` and `openspec/config.yaml` (the `serve` rule, the commands) [brief 10] [leader]
- [x] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, the long `equivalence` run, `openspec validate watch-folder-import --strict` [brief 10] [leader]

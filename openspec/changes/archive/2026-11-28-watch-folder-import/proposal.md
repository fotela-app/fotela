# Proposal

> Written 2026-11-26 as an outline; rewritten 2026-11-28 after the premise was checked against the code and the user settled the open questions (recorded in design.md, "Decisions").

## Why

D15 (settled by the user on 2026-11-27: the watched folder is one of two ways in at first, beside upload from the web page): phone photos arrive through a folder that an existing sync tool fills (Syncthing, PhotoSync), and fotela imports what appears there. Plan P1's criterion: drop 1000 files into a watched folder and all are imported, none twice, with nobody touching anything.

## What Changes

- A watched folder is configured per library, with the server stopped: `fotela watch add <dir> --library <slug> [--delete-after-import]`, `fotela watch list`, `fotela watch remove <dir>`. The configuration is an instance document, `watch.json`, in the data directory; it is truth, not cache.
- New files are imported once they are stable: the same size and modification time on two looks at least a settle period apart, and not a temporary name. Files in one folder that share a stem settle together, so a Live Photo's picture and video are paired as `fotela import` would pair them.
- The watcher runs inside `fotela serve`, on the writer thread, in small batches between web writes; `fotela watch run [--once]` runs it alone when no server is running. **This extends the rule "`serve` writes two things only"**: `serve` now also imports from configured watched folders (originals, sidecars, index rows), through the same import pipeline and write order.
- File-system notifications (`notify` 8.2) make an import prompt; a periodic full scan is what makes it correct, so a missed notification only delays.
- What the watcher has seen is remembered in a new index table, `watch_seen` (a cache outside the canonical dump, like `external_seen`), so a rescan reads no file it has already dealt with. `SCHEMA_VERSION` goes from 3 to 4.
- Files are left in place by default. With `--delete-after-import` a file is removed only after its asset is committed, the stored original has been read back and its hash matches, and the source file is still the size and time it was when read. That holds for files the library already had as well. Skipped and failed files always stay.
- `fotela watch list` (server stopped) and `GET /api/watch` (server running) show each folder, whether it is reachable, and every file skipped or failed with its reason.

Out of scope:

- Transport from the phone (someone else's app).
- Upload through the page (`pwa-upload`).
- Anything on the web page: no watch settings and no status view there; the route exists for a later change to use.
- Adding, removing or changing a watched folder while the server runs.
- A hold-and-report mode for a new folder's first files (the user decided against it, 2026-11-28).
- A per-folder ignore list (the default list only, until a real sync tool shows it is needed).
- Watching into an external library, or watching an external library's folder.
- Watching in encrypted mode (off there by default, plan 3.8; there is no encrypted mode yet).

design.md section 11 (the frozen on-disk format): not touched. Imports go through the same pipeline, so naming and write order are the existing ones; a sidecar's `sources[].kind` stays `"dir"`. `watch.json` is a new document, not a change to an existing one.

Decided by the user on 2026-11-28 (standing rules this change comes near):

- **`serve` may import** from watched folders (the rule in `CLAUDE.md` and `openspec/config.yaml` is reworded).
- **A new dependency and a new licence**: `notify` 8.2.x (CC0-1.0, already allowed). On Linux it brings `inotify` and `inotify-sys`, licensed ISC, which is not on the allow-list: `deny.toml` gets ISC as a per-crate exception for those two crates only. `notify` 9 was rejected: it also needs BSL-1.0 (`xxhash-rust`) and Rust 1.91.
- **The delete switch removes files outside the data directory**, under the checks above.
- **Sync tool: not named yet.** Ignored by default: dot-names (already the import rule; covers Syncthing's `.syncthing.*.tmp`), `*.tmp`, `*.part`, `*.partial`, `*.crdownload`, `~*`. Everything else relies on the settle rule.

## Capabilities

### New Capabilities

- `watch-folder`: importing what appears in a folder without anyone asking.

## Impact

- `fotela-index`: table `watch_seen`, `SCHEMA_VERSION` 4 (the index is rebuilt on first open; no migration).
- `fotela-core`: `import.rs` gains an entry that imports chosen files and says what became of each; new module `watch/` (configuration, the stability rule, import-and-delete, the runner thread).
- `crates/fotela/src/main.rs`: `watch add|list|remove|run`.
- `serve.rs`: starts the watcher, `GET /api/watch`.
- `Cargo.toml`, `Cargo.lock`, `deny.toml`: `notify` 8.2, ISC exception for `inotify` and `inotify-sys`.
- `CLAUDE.md`, `openspec/config.yaml`: the `serve` rule.

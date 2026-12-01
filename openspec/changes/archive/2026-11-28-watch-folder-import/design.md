# Design

## Context

What the code does today (checked 2026-11-28):

- `Instance::import(slug, path)` walks a folder, groups files by (directory, lower-cased stem) into units, and for each batch stages every file (copies it into staging while hashing), then drops what the library already has, then commits in the fixed write order (design 6.2). Dedupe comes after staging, so calling it on a folder again copies every file again. Pairing a picture with its short video happens only inside one unit of one batch.
- `Writer` (`fotela-core/src/writer.rs`) owns the `Instance` in `serve`. `Writer::run(f)` runs a closure on the writer thread; an error from it other than `Error::Rejected` stops the writer for good.
- While `serve` runs it holds the exclusive lock, and every other command exits "in use".
- `external_seen` is an index table that remembers what `scan` read (size, modification time, hash); it is outside the canonical dump and empty after a rebuild.
- `MetaStore::put_doc(DocScope::Instance, name, bytes)` writes a whole document atomically in the data directory.
- `Env.tuning` holds the numbers tests need to change, set from `FOTELA_DEBUG_TUNING` by the binary.

## Goals / Non-Goals

**Goals:**

- Plan P1's criterion: 1000 files, no intervention, no duplicates, across a restart.
- The watcher is one more entrance to the import pipeline, not a second pipeline.
- A watched folder that is unplugged, emptied or unreadable never stops the web page from writing.

**Non-Goals:** as listed under "Out of scope" in the proposal.

## Decisions

**1. The watcher lives in the writer process, and `serve` may import.** A separate process would need the exclusive lock the server holds. The user extended the `serve` rule on 2026-11-28: besides the journal and thumbnails, `serve` imports from configured watched folders. `fotela watch run` is the same code without the HTTP server, for a machine that only collects.

**2. Configuration is changed only with the server stopped.** `watch add|list|remove` are ordinary commands and take the lock like every other. A running server reads `watch.json` once at start. Changing it live is left out: it would be a second writer of an instance document, or a write route, for something done once per phone.

**3. `watch.json` is an instance document and is truth.** `{"v":1,"folders":[{"dir":"<absolute, canonical>","library_id":"…","delete_after_import":false}]}`, written with `put_doc(DocScope::Instance, "watch.json", …)`. It names the library by id, so renaming a slug later does not orphan it. It belongs to the durable set: a restored data directory watches the same folders. `watch add` refuses a folder that does not exist, that contains or is inside the data directory, an external library's folder or another watched folder, and refuses an external library as the target.

**4. Scan is the truth, notifications are a hint** (user: `notify` 8.2 plus the scan, 2026-11-28). `notify` watches each folder recursively and its events only wake the scan early. A full listing runs at least every `watch_scan_every` (60 s). If `notify` cannot watch a folder (network mount, limit reached), the watcher says so in its status and carries on with the periodic scan. Nothing is ever imported because of an event alone.

**5. The stability rule compares two looks, never a file's age.** A file is stable when a look finds it with the same size and modification time as a look at least `watch_settle` (10 s) earlier. Sync tools keep the phone's modification time, so "older than N seconds" would call a half-copied file stable. The rule is a pure step function over (listing, what was pending, what is in `watch_seen`, now), with `now` passed in as milliseconds (the watcher reads a monotonic clock, so a change of the wall clock cannot make a file look settled), so its tests do not sleep. While anything is pending the watcher looks again every `watch_settle`. Known limit, stated in the docs: a copy that stalls for longer than the settle period without a temporary name is imported truncated, and the complete file later becomes a second asset.

**6. Files settle by unit.** A unit is the files of one directory sharing a lower-cased stem, as in `import`. A unit is handed to the importer only when every member not yet in `watch_seen` is stable. So `IMG_1.HEIC` and `IMG_1.MOV` arriving seconds apart become one asset. If the video arrives after the picture was imported, it becomes its own asset, and `fotela repair --pair-live-photos` joins them (existing behaviour for halves imported apart).

**7. Ignored names.** Dot-names at any depth (the import rule), and files named `*.tmp`, `*.part`, `*.partial`, `*.crdownload` or `~*` (ASCII case-insensitive). Ignored files are not listed anywhere. Symbolic links are not followed, as in `import`.

**8. `watch_seen` remembers every file dealt with**, keyed by (watched folder, relative path), with size, modification time, an outcome (`imported`, `duplicate`, `skipped`, `failed`), the reason for the last two, and the content hash when known. A file whose size and time match its row is not read again. A row whose file is gone is forgotten. `skipped` and `failed` rows are what `watch list` and `/api/watch` show. A `failed` row is retried when the file's size or time changes, and on every start of the watcher. It is a cache: outside the canonical dump, empty after a rebuild, and then every file is staged once more and found to be a duplicate. `SCHEMA_VERSION` 3 → 4.

**9. Import gets an entry for chosen files.** `Instance::import_units(lib, units)` runs the existing batch code on the given units and returns, per file, what became of it (new asset, already in the library, skipped with reason, failed with reason) with its content hash. `Instance::import` keeps its behaviour and report. Write order, the `.importing` marker and the failpoints are unchanged; this is a change to who calls the batch, not to the batch.

**9a. Purged content does not come back.** `import_units` skips a file whose content hash is in the library's purged set ("this content was purged"), as `scan` and `repair --adopt-orphans` do: files stay in a watched folder by default and `watch_seen` is empty after every rebuild, so without this a purged photo would return on its own. `fotela import`, a deliberate act, still re-imports purged content (design 6.5). Added during the build; not asked of the user beforehand.

**10. Work is split between two threads.** The watch thread lists folders, applies the stability rule and holds the `notify` watchers; none of that needs the `Instance`. Only importing a batch, writing `watch_seen` rows and deleting sources run on the writer thread through `Writer::run`, at most `watch_batch_files` (64) files per job, so web writes queue behind one small batch and not behind a thousand files. The status is published after every batch, so a long import can be watched. A job returns `Ok` with a report for everything that concerns the watched folder (unreadable file, vanished folder); only a failure of the data directory itself is an `Err`, and that is exactly when the writer should stop.

**11. A folder that is not there.** Unreachable, or not a directory: the folder is reported `offline`, nothing is imported, no `watch_seen` row is forgotten, and the next scan tries again. An empty folder is just empty; the watcher never removes assets, so the "empty while the library has assets" guard of external libraries has no counterpart here.

**12. Delete after import** (user: build it, strict, 2026-11-28). For a folder with the switch, after the batch's index transaction, for each file that is a new asset or already in the library:
   1. read the stored original back in full and hash it; it must equal the hash the file was staged with;
   2. the source file must still be the one that was listed: its relative path made of plain names only, no symbolic link on the way, a regular file, the size and modification time it was listed with, and, read once more, the same hash (an edit can keep both size and time);
   3. remove the source file.
   If 1 fails the file stays and is listed `failed` ("the stored original does not match"); if 2 fails it stays and is looked at again as a changed file (or, when it still has the listed size and time, is listed `failed` so that it is not read again at every look); if 3 fails it stays and is listed `failed` with the system's reason and its hash, so it is not copied again. Skipped and failed files are never removed. Directories are never removed. A crash between the commit and the removal leaves the file; the next scan stages it, finds it in the library, and removes it under the same checks. No `watch_seen` row is written for a removed file. Failpoint `watch.before_delete` sits between the index transaction and the first removal.

**13. Tuning.** `watch_settle_ms` (10 s), `watch_scan_every_ms` (60 s), `watch_batch_files` (64) join `Env.tuning` and `FOTELA_DEBUG_TUNING`; they are not user configuration.

**14. `fotela watch run [--once]`.** Opens the data directory exclusively (so recovery runs), starts the writer and the watcher, and runs until interrupted. `--once` scans until nothing is pending and exits: 0, or 1 if any file is listed failed, a folder is unreachable or a folder has a problem (its library is gone); 2 when no folder is configured. It is what a timer job and the tests use.

**15. Status.** `fotela watch list [--json]` reads `watch.json` and `watch_seen`: per folder its library, the switch, whether it is reachable now, counts by outcome, and the skipped and failed files with reasons. `GET /api/watch` answers the same from the running watcher, plus the time of the last finished scan and whether notifications are working for the folder. The route is read-only and behind the same loopback guard as every other.

## Risks / Trade-offs

- **A truncated import is permanent as a path.** The settle rule and the ignore list make it unlikely; they cannot make it impossible without knowing the sync tool. The asset can be trashed and purged like any other.
- **The delete switch and two-way sync.** A sync tool that mirrors deletions will remove the photo from the phone. The command's help and the docs say so; the default is to keep.
- **`SCHEMA_VERSION` bump** rebuilds every existing index on first open (17 s per 100,000 assets, design 8.2) and empties `external_seen`, so the next `scan` of an external library hashes every file once.
- **`notify` on three platforms** is tested only through the periodic-scan-independent behaviour; a test that depends on an event arriving would be flaky, so the tests set `watch_scan_every` low and assert outcomes, and one test per platform reports whether an event was seen without failing on it.

## Open Questions

None that block the build. For the user, later: which sync tool, and then whether its temporary names need a per-folder ignore list.

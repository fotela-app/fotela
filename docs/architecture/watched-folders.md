---
title: Watched folders
status: current
last_reviewed: 2026-12-04
applies_to: [crates/fotela-core/src/watch/]
---

# Watched folders

`fotela-core/src/watch/` (design §26) imports what a sync tool drops into a folder. `watch.json` in the data directory (an instance document, truth, changed only by `fotela watch add|remove` while no server runs) names each folder, its library by id, and the delete switch. `settle.rs` lists a folder and decides what is ready: a file is stable when two looks at least `watch_settle_ms` (10 s) apart found the same size and modification time (never by the file's age: sync tools keep the phone's times); files of one directory sharing a stem become ready together, so a Live Photo pairs; dot-names, `~*`, `*.tmp`, `*.part`, `*.partial`, `*.crdownload` are ignored. `run.rs` is the `fotela-watch` thread (`WatchHandle`, started by `serve` and by `fotela watch run`; `serve` starts it with no folder as well, and `WatchHandle::reload` makes it read `watch.json` again, §26.4): `notify` 8.2 events only wake it early, a full listing runs at least every `watch_scan_every_ms` (60 s), and ready units go to the writer thread in batches of about `watch_batch_files` (64) through `Writer::run` → `Instance::watch_import` (`apply.rs`) → `Instance::import_units` (the same batch code as `import`). What was dealt with is remembered in the index table `watch_seen` (a cache outside the canonical dump, like `external_seen`; failed files are retried at each start). An unreachable folder is reported (`reachable: false`), never an error. `GET /api/watch` and `fotela watch list` show each folder with its skipped and failed files. `notify` stays below 9 (9 needs BSL-1.0 and Rust 1.91); `deny.toml` allows ISC for `inotify` and `inotify-sys` only. The three tuning values are set in tests through `FOTELA_DEBUG_TUNING`. Content that was purged is skipped, as in `scan` (`fotela import` still re-imports it). No real sync tool has been tried. The tests run in CI on Linux, macOS and Windows on every pull request.

## 26. Watched folders

OpenSpec change `watch-folder-import`, plan D15. Photos on a phone are put into a folder by a ready-made sync tool (Syncthing, PhotoSync and the like), and fotela imports the files that appear there by itself, so nobody has to type a command. The code is in `fotela-core/src/watch/`.

### 26.1 Configuration

- `fotela watch add <folder> --library <slug> [--delete-after-import]`, `fotela watch list`, `fotela watch remove <folder>`. The configuration is an instance document in the data directory, `watch.json` (`{"v":1,"folders":[{"dir","library_id","delete_after_import"}]}`), written through `MetaStore::put_doc`. It is **truth**, not a cache: a restored data directory watches the same folders. It records the library by id, not by slug. It is a new document, and not one of the formats fixed in §11 is changed; for a sidecar imported through a watched folder, `sources[].kind` is still `"dir"`.
- **The configuration is changed only while the server is stopped.** These three commands need the lock like any other command, and while `serve` runs they report "in use"; `serve` reads the configuration once at start. Changing it while the server runs is not built.
- `watch add` refuses: a folder that does not exist; one that contains or is contained in the data directory; one that is the same as, or contains or is contained in, the folder of an external library or of another watched folder; one whose target is an external library.
- `Instance::watch_change` turns a folder's delete switch on or off and keeps what the index remembers of it. A file already dealt with is not read again, so turning the switch on removes only files dealt with from then on; removing the folder and adding it again with the switch forgets the rows, and every file still there is read again and removed once it is proven to be in the library (§26.6). `watch_remove` and `watch_change` find the folder by the name recorded before they look at the disk, so a folder on a share that hangs can still be removed.

### 26.2 When a file counts as "finished writing"

- **Look twice; do not look at the file's age** (`settle.rs`). A file is stable only if two looks, at least one settle period apart (`watch_settle_ms`, 10 seconds by default), find the same size and the same modification time. Sync tools keep the modification time of the phone, so "modified more than N seconds ago" would treat a half-copied file as finished. The decision is a pure function that takes the time as an argument (at run time it uses a monotonic clock, so changing the system time does not affect it), so its tests do not sleep.
- **Stable by group.** Files in one folder with the same file stem (case-insensitive) form a group, as in the grouping of `import`; a group is handed to the import as a whole only when all its not-yet-handled files are stable. So an `IMG_1.HEIC` and an `IMG_1.MOV` that arrive one after the other are paired into one asset. A video that arrives after its picture has already been imported becomes an asset of its own, and `fotela repair --pair-live-photos` merges them.
- **Names that are not looked at**: anything with a part, at any level, that starts with `.` (as `import` already does, and Syncthing's `.syncthing.*.tmp` is included), anything starting with `~`, and anything ending in `.tmp`, `.part`, `.partial` or `.crdownload` (case-insensitive). These files are not imported and do not appear in any list. Symbolic links are not followed. Which sync tool will be used is not yet decided by the user, so there is no ignore list that can be set per folder.
- **A known limitation**: a copy that does not use a temporary name and pauses for longer than the settle period is taken as finished, and half a file is imported; later the complete file becomes a second asset. The first one can go to the trash and be purged like any other asset. (Content that is in the trash and met again in a newly seen file is restored, not imported anew: §33.5.)

### 26.3 The scan is exact; the notification is only a reminder

- `notify` 8.2 watches each watched folder (recursively), and its events are used only to bring the next scan forward; the folder is fully listed at least every `watch_scan_every_ms` (60 seconds by default). **No file is imported on the strength of an event alone.** Events caused by reading a file (`Access`) do not count, or the watcher would wake itself.
- When notifications cannot be installed for a folder (a network drive, the system limit reached), `notifications` in the status is `false`, and the timed scan works as usual. When a folder disappears and comes back, it is installed again.
- **Dependencies and licences** (decided by the user on 2026-11-28): `notify` itself is CC0-1.0; the `inotify` and `inotify-sys` that it brings in on Linux are ISC, which is not on the allow-list, and `deny.toml` makes an exception for only these two packages. `notify` 9 is not used: it also needs BSL-1.0 (`xxhash-rust`) and Rust 1.91; `Cargo.toml` pins it to `>=8.2, <9`.

### 26.4 Who writes

- **The watcher is inside the writing process.** A separate process cannot get the exclusive lock that `serve` holds. Imports from the configured watched folders (originals, sidecars and the index rows) are one of the things `serve` writes (the full list is in `CLAUDE.md`, "Rules specific to this project"); they go through the same import pipeline and the same write order. `fotela watch run [--once]` is the same code without HTTP.
- **Two threads share the work** (`run.rs`). The `fotela-watch` thread lists folders, decides what is stable and holds `notify`; none of this touches the `Instance`. Importing a batch, writing `watch_seen` and removing source files are done on the writer thread through `Writer::run`, at most about `watch_batch_files` (64 by default) files at a time (a group is never split), so an operation from the page waits behind only a small batch. The status is updated after each batch.
- **A folder's trouble never becomes an error.** An error other than `Rejected` in `Writer::run` stops the writer thread for good, so a file that cannot be read or a folder that has disappeared is returned as `Ok` in the form of a report; only trouble with the data directory itself is an `Err`. Once the watcher runs, reading `watch.json` and the index again (at a reload, and for the counts after a change) is refused rather than failed, whatever went wrong: at a reload the folders watched before go on and say why; after a change the counts wait for the next one.
- **Reading `watch.json` again** (OpenSpec `admin-console`, D1). `WatchHandle::reload` sends the thread a `Reload`; it is taken after the pass under way, and without the once-a-second wait that notifications have. The thread reads the folders and what the index remembers of each, on the writer thread, as at the start: folders that left `watch.json` are no longer listed and their notifications are stopped; folders that came are watched; a folder that stays is built again from the index (so one that `watch_remove` forgot and `watch_add` brought back starts afresh), keeping what only a running watcher knows: the files that are settling, whether notifications work, and the files that failed since the start, which are not tried again before the next start. When `watch.json` cannot be read, the folders watched before are watched still and each one's `problem` says why, until a reload reads it. `reload` answers `false` when the thread has stopped. Nothing sends it yet: `watch.json` is still changed only while no server runs. When a folder is unreachable, the status is `reachable: false`, nothing is imported, no row of `watch_seen` is forgotten, and it is tried again next time.
- **The entry point of the import** is `Instance::import_units(lib, units)`: it imports only the given files and says the result for each (a new asset, already in the library, skipped and why, failed and why) together with the content hash. **Purged content does not come back by itself**: this entry skips a file whose content hash is in the "purged set" (`skipped`, "this content was purged"), as `scan` and `repair --adopt-orphans` do; by default the file stays in the watched folder, and after a rebuild `watch_seen` is empty again, so without this check a photo that was purged would come back by itself. `fotela import` is something a person asks for explicitly, and it can still import purged content again (6.5). The batch code is still the one of `import`, and the `.importing` marker, the write order and the failpoints are unchanged.

### 26.5 Remembering the files that were dealt with

The index table `watch_seen` has the key (watched folder, relative path) and records the size, the modification time, the result (`imported`, `duplicate`, `skipped`, `failed`), the reason and the content hash. A file whose size and time agree with the record is not read again. When a file is gone, its row is forgotten. A `failed` row is tried again after the file changes, and also once each time the watcher starts. Like `external_seen`, it is a cache: it is not in the canonical dump and is empty after a rebuild, when every file is read again and found to be already in the library.

Adding it changed `SCHEMA_VERSION`, which rebuilds an existing index when first opened (about 17 seconds for 100,000 assets, 8.2) and empties `external_seen` with it, so the next `scan` of an external library hashes every file again. The same holds for any schema change.

### 26.6 Delete after import

`--delete-after-import` is one switch per folder, and by default it does not delete. It is the **only** code in fotela that deletes files outside the data directory (`remove.rs`), so every step proves things again and does not trust what happened a moment ago. After the batch's index transaction is committed, for each file that is "a new asset" or "already in the library", in turn:

1. The index has a blob with the same hash in this library; if not, the file is kept (`failed`).
2. The original in the library is read back whole and its hash is computed; it must equal the hash at import; if not, the file is kept (`failed`: "the stored original does not match").
3. Every part of the source file's path is an ordinary name, every directory on the way is a real directory (not a symbolic link), the file itself is an ordinary file, its size and modification time are still as when the folder was listed, and when its content is read again the hash is still the same; if any of these does not hold, it is left alone: a file that changed or disappeared is left for the next look; one whose size and modification time did not change but whose content did is recorded as `failed` ("the file is not the one that was imported; it stays") and is not read again each time.
4. Only now is it deleted. A file that cannot be deleted is kept, with the reason and the hash recorded, and is not copied again.

Skipped and failed files are never deleted; directories are never deleted. If the process is killed after the commit and before the deletion, the file is still there; the next scan reads it again, finds it already in the library, and deletes it under the same checks. The failpoint `watch.before_delete` is between the index transaction and the first deletion.

**Sync tools and deletion**: a tool that syncs both ways will pass this deletion back to the phone. The command's help says so.

### 26.7 Seeing what happens

`fotela watch list [--json]` (while the server is stopped) and `GET /api/watch` (while the server runs, read-only, inside the same this-computer-only check) give, for each folder: the library, the switch, whether it can be reached now, counts by result, and the skipped and failed files with their reasons. A running watcher also gives the number of files that are not yet stable, whether notifications work, and the time of the last scan. `fotela watch run --once` scans until no file is waiting and then exits: 0; 1 when there are failed files, or a folder is unreachable or in trouble (for example its library is gone); 2 when no watched folder is configured.

### 26.8 Verification

The cases in the spec and the tests that pin them:

| Case | Test |
|---|---|
| A thousand files; killed in the middle | `fotela/tests/watch_bulk.rs`: `a_thousand_files_are_all_imported_once_although_the_watcher_is_killed_in_the_middle` (identical, item by item, to the list of originals from one `fotela import`; about 100 of 400 were imported when it was killed) |
| A picture and its video | `settle.rs`: `a_picture_and_its_video_are_ready_together_or_not_at_all`; `fotela-core/tests/watch_run.rs`: `a_picture_and_its_video_dropped_together_become_one_asset` |
| The server keeps writing as usual | `fotela/tests/watch_serve.rs`: `an_operation_is_recorded_while_a_large_drop_is_being_imported` (it prints how many had been imported at that moment; on this machine, in three runs, number 8, 1 and 8 of 600) |
| A file that is copied in slowly; a very old modification time | `settle.rs`: `a_file_that_grew_between_looks_starts_waiting_again`, `a_file_with_last_years_modification_time_still_needs_two_looks`; `watch_run.rs`: `a_file_still_growing_is_not_imported_until_it_stops` |
| Temporary names | `settle.rs`: `temporary_and_hidden_names_are_ignored` |
| Scan again after a restart; after a rebuild | `watch_run.rs`: `nothing_is_imported_twice_across_a_restart`; `watch_bulk.rs`: `after_a_rebuild_a_rescan_adds_nothing` |
| The folder is not touched by default | `fotela-core/tests/watch_apply.rs`: `the_folder_is_as_it_was_without_the_switch`; `watch_bulk.rs`: `the_watched_folder_is_as_it_was_after_a_thousand_imports`; `watch_serve.rs`: `the_folder_is_as_it_was_after_its_files_are_imported` |
| The cases with the switch | `fotela-core/tests/watch_remove.rs` (one test for each reason to "keep"); `with_the_switch_*` in `watch_apply.rs`; `watch_bulk.rs`: `with_the_switch_a_thousand_files_leave_an_empty_folder_and_a_full_library` |
| Killed between commit and deletion | `watch_bulk.rs`: `killed_between_commit_and_removal_the_file_is_removed_after_a_restart_and_there_is_one_asset` |
| Files added while stopped | `watch_run.rs`: `files_already_in_the_folder_are_imported_after_start`, `scanning_once_imports_everything_and_returns` |
| The folder disappears and comes back | `watch_run.rs`: `a_folder_that_disappears_is_reported_offline_and_the_writer_keeps_working`; `watch_serve.rs`: `a_folder_that_disappears_is_reported_offline_and_writes_go_on` |
| Configuration and the refusals | `fotela-core/tests/watch_config.rs`; `fotela/tests/watch_cli.rs` |
| Reading `watch.json` again | `watch_run.rs`: `with_no_watched_folder_the_watcher_runs_and_takes_one_added_on_reload`, `a_folder_removed_and_reloaded_is_no_longer_imported_from_and_the_one_that_stays_keeps_what_it_knew`, `a_reload_that_cannot_read_watch_json_says_why_and_the_folders_and_the_writer_go_on`; `watch_cli.rs`: `watch_run_with_no_folder_exits_2_rather_than_waiting` |
| Turning the switch | `watch_config.rs`: `turning_the_switch_changes_only_the_switch_and_keeps_what_was_seen`, `changing_a_folder_that_is_not_watched_is_refused_and_writes_nothing` |
| Seeing it | `watch_cli.rs`: `watch_list_shows_a_skipped_file_with_its_reason`; `watch_serve.rs`: `the_status_route_reports_each_folder`, `a_skipped_file_is_listed_with_its_reason_and_left_in_place` |

No test depends on a notification really arriving: in the tests the scan interval is made small and they pass on the timed scan; with the callback of `notify` replaced by an empty one, all of `watch_run.rs` still passes (tried on 2026-11-28). Purged content: `a_purged_photo_still_in_the_folder_does_not_come_back` in `watch_apply.rs`.

**One run with the default parameters** (release build, `FOTELA_DEBUG_TUNING` not set, flushing to disk on, 2026-11-28, this machine): 1000 synthetic files of about 1 MB each (957 MB in all) took 23 seconds for `fotela watch run --once`, 10 seconds of which were the settle period; a second run took under 1 second and read nothing; `verify --full` found 0 errors.

### 26.9 What is not done, and what is not verified

- **A real sync tool has never been connected.** All the tests use synthetic files and the rhythm in which the tests themselves write files. How Syncthing and PhotoSync really name their temporary files, and whether a copy can pause for a long time, have not been looked at.
- **Linux and Windows have run only in CI**, where the tests pass on all three platforms; the maintainer's machine has only macOS. The backends of `notify` on Linux (inotify) and Windows run only in CI tests, and since the tests do not depend on notifications arriving, it is not verified that notifications really work with those two backends. The test in `settle.rs` that "a name that is not valid UTF-8 must be reported" can run only on Linux.
- With the switch, a source file whose content is an asset in the trash is not deleted and is listed as skipped (§33.5).
- Watched folders on a network drive; how long each listing of a folder takes when it has tens of thousands of files (not measured).
- Not done: a settings and status page on the web; changing the configuration while the server runs; importing a few pictures from a new folder first and continuing after a person has looked (decided by the user on 2026-11-28 not to do); an ignore list per folder; watched import into an external library; a watched folder in encrypted mode (plan §3.8, off by default).

---

---
title: The trash
status: current
last_reviewed: 2026-12-01
applies_to: [crates/fotela-core/src/trash.rs, crates/fotela-protocol/src/trash.rs]
---

# The trash

Design §33, OpenSpec `trash-and-gc`. `fotela-core/src/trash.rs` empties the trash in a `Run`: `begin` writes the run document (`fotela-protocol/src/trash.rs`, `meta/<slug>/trash/<ULID>.json`, truth, golden test, never read by the index), each `step` re-checks and purges 64 assets in one writer job, `finish` writes the outcome once. `delete_asset_files` (`ops.rs`) removes thumbnails, blobs, then the sidecar; a blob that cannot be removed (`StoreError::Io` of that file only) becomes a `Leftover` and the sidecar goes all the same: a sidecar left behind would bring the asset back after an interrupted import, or give its id to a re-import that a later rebuild then purges. Leftovers are retried by the next emptying when no row has that hash or locator; recovery and a rebuild record theirs in a run document of their own (actor `recovery`). Content met again is restored by `import`, by uploads (a known hash too) and by files newly seen in a watched folder (`watch_baseline`: no path of the unit known before), never by `scan`; the delete-after-import switch keeps a file whose content is in the trash. `/t/…?trash=1` answers trashed assets only; `/o/` never does; `has` lists `trashed`.

## 33. The trash and emptying it

OpenSpec change `trash-and-gc` (plan §3.16). The journal has long had `asset.trash`, `asset.restore` and `asset.purge`, and the index knows them, but a person could reach them only with `fotela debug op` or a hand-written request; there was no place to look at the trash and nothing to empty it.

Decided by the user (2026-11-30): `serve` does not empty the trash by itself by default, only with `--empty-trash`; the page can put assets in, look at them and restore them, but **cannot delete permanently** (to be done separately later, when it will need a typed confirmation, and will have to replace the rule "the write API destroys nothing"); content that is added again is restored; every emptying leaves an audit file; synchronised deletion between devices is another change, `delete-sync`. Three more things were agreed: `serve` writes one more thing, `SCHEMA_VERSION` 5 → 6, and what the audit file looks like.

### 33.1 Commands

`fotela trash add <asset>... --library <library>`, `trash list`, `trash empty [--older-than 30d] [--apply]`, `fotela restore <asset>...`, all of which accept `--json`, and the actor is `cli`. Putting in and restoring are one operation each; if one id is not known, the whole thing is rejected and nothing is recorded. `empty` without `--apply` only says what it would do; `--older-than` is a whole number of days, and `0d` means all. When there are files that cannot be deleted the exit code is 1. `trash list` opens in the writing way: when the index is missing or old, a read-only open cannot list it.

### 33.2 Emptying

`fotela-core/src/trash.rs`. One emptying is a `Run`: `begin` lists those that are due and writes the audit file; `step` takes 64 at a time and, **in the same writer job**, checks again that they are still in the trash and old enough, and then commits `asset.purge`; `finish` writes the outcome. In `serve` each step is a separate writer job, and other requests carry on in between. The check is not in `validate_op` or `apply_record`: the meaning of the purge operation has not changed.

The audit file `meta/<library>/trash/<ULID>.json` (`fotela-protocol/src/trash.rs`, a byte-for-byte golden test): `v`, `run_id`, `actor`, `older_than_s`, `started`, `planned`, and at the end `outcome` is added (`finished`, `purged`, `kept`, `leftovers`). It is written before anything is deleted; if it cannot be written nothing is deleted; a finished one is never changed again; one without `outcome` is one that died halfway. The index never reads it. When there is nothing to empty it is not written. It is a new truth file, and its format from now on only grows and never changes.

`serve --empty-trash`: once one minute after start, then once a day, clearing only what is older than 30 days, and the actor is `trash`. A clock that jumps forward makes it empty earlier; this is accepted (one more reason for it to be off by default). The three times can be changed through `FOTELA_DEBUG_TUNING` (`trash_empty_first_ms`, `trash_empty_every_ms`, `trash_retention_s`), for tests.

### 33.3 Files that cannot be deleted

Before, a failure to delete an original was an `Err`: the writer thread stopped there; the next start replayed up to that record, deleted again, failed again, and **the whole data directory could not be opened** (reproduced first, then changed). Now only one case is tolerated, "this one file cannot be deleted": it is noted down (`Leftover`), and thumbnails, other files and the sidecar are deleted all the same. A fence that has closed, or a sidecar that cannot be deleted, is still an `Err`.

Why the sidecar is deleted all the same: a sidecar left behind is more dangerous. The recovery after an interrupted import rereads all sidecars but replays only from `applied_seq + 1`, so a purged asset would come back into the live index, different from a rebuilt one; importing the same content again would see the old sidecar at that key and reuse the old id, and a later rebuild, replaying the purge, would delete the newly imported file. The original that is left behind is an orphan whose content has been purged: `verify` reports it, and `repair --adopt-orphans` does not take it in.

The next emptying retries those recorded in the audit files, after first confirming that no row in the index has this hash or this location, and that the file's content is still the recorded one. Files that could not be deleted during start-up recovery and rebuild also each get an audit file (actor `recovery`), so they too are retried. If an emptying meets a file that cannot be deleted and is then killed halfway, that file is recorded nowhere: `verify` can find it, and nothing retries it.

A purge now really deletes thumbnails (`DerivedStore::remove_derived`, all kinds and versions of this hash, and only in this library's cache on this machine). A thumbnail being made: after storing it, look once more whether the row is still there, and delete it if not.

### 33.4 Routes and the page

- `GET /api/v1/libraries/{slug}/trash?after=&limit=`, read permission: the timeline's items plus `trashed_at` and `kept_until`, the newest put in first, `more`, `next`.
- `/t/<id>/<side length>?trash=1`, read permission, answers **only** assets that are in the trash, `private, no-cache`. Without it the answer is 404 as before; `/o/` is always 404.
- The list of libraries gains `trashed` (a count). Putting in and restoring use the existing write API, which still does not accept `asset.purge`.
- The page gains two addresses, `/trash/{slug}` and `/trash/{slug}/{asset_id}`: a person who can write has "Move to trash" and "Undo" in the viewer, and "Restore" in the trash; a read-only person can see it and has no buttons. A video in the trash has only one frame and is not played.

### 33.5 Content that is added again

Before, content that the library already had always counted as "already there", also when it was in the trash, so a photo that was added again would still be emptied when its time came. Now:

| Where it comes from | How |
|---|---|
| `fotela import` | restored, counted in the report |
| upload (with or without a hash, the same) | restored, still answers `duplicate` |
| watched folder | only a **newly seen** file is restored |
| `fotela scan` | never restores (an external library's files are always there) |

Restoring is one `asset.restore` after the index transaction of that batch, only for those that are really in the trash at that moment (otherwise it would stamp the changes feed for nothing). One that died before that is still in the trash, and a second time restores it.

"Newly seen" in a watched folder: `watch_baseline` in the index records that a folder has been walked completely once; without that row nothing is restored (a rebuild clears it, and so does being killed halfway); once it is there, a unit is restored only if **all** the paths in it have never been seen, so an old file that only had its time changed, and a file that failed before and is retried, do not count. A watched folder with something in it that cannot be listed (an unreadable subfolder) never gets this row. In a folder with the delete switch, a file whose content is still in the trash is not deleted and is listed as skipped.

`has` gains `trashed`: a client that asks before it uploads will not upload again what the person has just deleted.

### 33.6 Costs, what was not done, what is not verified

- `SCHEMA_VERSION` 5 → 6: an existing index is rebuilt the first time it is opened, an external library's next `scan` hashes every file again, the changes feed's positions are answered 410 once, and the first pass of a watched folder restores nothing.
- Permanent deletion in the page, multi-select, a retention period set per library, and synchronised deletion between devices: none was done. For the deferred clean-up on the backup side see §34.
- Thumbnails in another computer's cache (`FOTELA_CACHE`) are not deleted here.
- Verification (measured on 2026-11-30, macOS): the `equivalence` long run took 1159 seconds and the `follow` long run 488 seconds, and both passed; the release smoke test and the whole walk with a real browser passed. `equivalence` was run before the last few changes (those after the routes), which did not touch the index or the journal.
- The user has not used it with a real library and a phone. On Linux and Windows it runs only in CI (on every pull request); on Windows an original that is being read cannot be deleted and becomes a leftover file, which has not been tested.
- "Other requests are answered during emptying": the test counts that there are answers, which cannot prove that they fall between two batches.
- A fault in the emptying itself does not stop the server: an audit file that cannot be written or listed is `Rejected` (nothing is deleted, try again the next day), a failure to write the ending only warns, and a position in a record that does not follow the rules is skipped; a fence that has closed, or a failure to write the journal, still stops the writer thread as before (found in review and changed, with a test).
- The location of a leftover file is later used by an import of the same content, and that import is killed after the rename and before the sidecar is written: the retry will delete it as a leftover. Importing again brings it back (the source file of `import` is still there; upload and watched folders do not accept purged content). Accepted.

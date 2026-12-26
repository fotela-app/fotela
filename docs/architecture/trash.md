---
title: The trash
status: current
last_reviewed: 2026-12-14
applies_to: [crates/fotela-core/src/trash.rs, crates/fotela-protocol/src/trash.rs, crates/fotela/src/maintenance.rs]
---

# The trash

Design §33, OpenSpec `trash-and-gc`. `fotela-core/src/trash.rs` empties the trash in a `Run`: `begin` writes the run document (`fotela-protocol/src/trash.rs`, `meta/<slug>/trash/<ULID>.json`, truth, golden test, never read by the index), each `step` re-checks and purges 64 assets in one writer job, `finish` writes the outcome once. `delete_asset_files` (`ops.rs`) removes thumbnails, blobs, then the sidecar; a blob that cannot be removed (`StoreError::Io` of that file only) becomes a `Leftover` and the sidecar goes all the same: a sidecar left behind would bring the asset back after an interrupted import, or give its id to a re-import that a later rebuild then purges. Leftovers are retried by the next emptying when no row has that hash or locator; recovery and a rebuild record theirs in a run document of their own (actor `recovery`). Content met again is restored by `import`, by uploads (a known hash too) and by files newly seen in a watched folder (`watch_baseline`: no path of the unit known before), never by `scan`; the delete-after-import switch keeps a file whose content is in the trash. `/t/…?trash=1` answers trashed assets only; `/o/` never does; `has` lists `trashed`.

## 33. The trash and emptying it

OpenSpec change `trash-and-gc` (plan §3.16). The journal has long had `asset.trash`, `asset.restore` and `asset.purge`, and the index knows them, but a person could reach them only with `fotela debug op` or a hand-written request; there was no place to look at the trash and nothing to empty it.

Decided by the user (2026-11-30): `serve` does not empty the trash by itself by default, only with `--empty-trash`; the page can put assets in, look at them and restore them, but **cannot delete permanently** (to be done separately later, when it will need a typed confirmation, and will have to replace the rule "the write API destroys nothing"); content that is added again is restored; every emptying leaves an audit file; synchronised deletion between devices is another change, `delete-sync`. Three more things were agreed: `serve` writes one more thing, `SCHEMA_VERSION` 5 → 6, and what the audit file looks like. Later (OpenSpec `admin-console`, U2 and U6, 2026-12-04) an administrator can have `serve` empty the trash from the page, of what the daily emptying would remove and no more (§33.4), and neither emptying removes anything while a backup folder is set up and its newest backup is not known to be complete (§33.2).

### 33.1 Commands

`fotela trash add <asset>... --library <library>`, `trash list`, `trash empty [--older-than 30d] [--apply]`, `fotela restore <asset>...`, all of which accept `--json`, and the actor is `cli`. Putting in and restoring are one operation each; if one id is not known, the whole thing is rejected and nothing is recorded. `empty` without `--apply` only says what it would do; `--older-than` is a whole number of days, and `0d` means all. When there are files that cannot be deleted the exit code is 1. `trash list` opens in the writing way: when the index is missing or old, a read-only open cannot list it.

### 33.2 Emptying

`fotela-core/src/trash.rs`. One emptying is a `Run`: `begin` lists those that are due and writes the audit file; `step` takes 64 at a time and, **in the same writer job**, checks again that they are still in the trash and old enough, and then commits `asset.purge`; `finish` writes the outcome. In `serve` each step is a separate writer job, and other requests carry on in between. The check is not in `validate_op` or `apply_record`: the meaning of the purge operation has not changed.

The audit file `meta/<library>/trash/<ULID>.json` (`fotela-protocol/src/trash.rs`, a byte-for-byte golden test): `v`, `run_id`, `actor`, `older_than_s`, `started`, `planned`, and at the end `outcome` is added (`finished`, `purged`, `kept`, `leftovers`). It is written before anything is deleted; if it cannot be written nothing is deleted; a finished one is never changed again; one without `outcome` is one that died halfway. The index never reads it. When there is nothing to empty it is not written. It is a new truth file, and its format from now on only grows and never changes.

`serve --empty-trash`: once one minute after start, then once a day, clearing only what is older than 30 days, and the actor is `trash`. A clock that jumps forward makes it empty earlier; this is accepted (one more reason for it to be off by default). The three times can be changed through `FOTELA_DEBUG_TUNING` (`trash_empty_first_ms`, `trash_empty_every_ms`, `trash_retention_s`), for tests.

In `serve` the daily round and the page's emptying (§33.4) are one round, `empty_all` in `crates/fotela/src/maintenance.rs`: every library of the list as it is then, one after the other, each through `empty_one` (`begin`, the steps, `finish`, each a writer job). Both are jobs of the server's one desk ([serve](serve.md), kind `trash`), so neither runs during a backup, a scan, a verify or a change to the libraries or the watched folders, and none of those starts while the trash is emptied (409 "the trash is being emptied"). The daily round first asks the writer whether anything is due (a library with something old enough, or files of an earlier emptying to try again) and takes the desk only then; finding it taken, it says so once and tries again after `min(trash_empty_every_ms, 60 s)` until it has run. While the server is [look only](operator-channel.md) no round begins, and one under way ends after its present step. Kept from emptying by a backup (`BackupDesk::purge_refusal`), it tries again after `min(trash_empty_every_ms, 1 h)`, so the trash is emptied within the hour of a complete backup rather than a day later; while the reason stays the same word for word it does not run, so `last.trash` stays the first refused round and the reason is said once (OpenSpec `admin-console`, found while building group 4). Each library also waits for the backup lock (`BackupDesk::purging`). How a round ended is the job's `last.trash`: `ok`, a summary ("3 purged (2048 bytes), 0 kept"), and the files that could not be removed as `findings` (`library`, `locator`, `content_hash`, up to 100). `begin` writes nothing until it has its record, and a record that cannot be written is a refusal, so nothing it meets stops the writer; a step that fails half-way stops it as any write does.

**Not while a backup is not complete** (U6, the user's decision of 2026-12-04). While a backup folder is set up, neither emptying removes anything until the newest backup in it is known to be complete: the round stops before each library, the page's request is refused (409), and both say why, the same sentence `GET /api/admin/trash` shows as `refused`. The reasons: the latest attempt failed, even after a complete backup (what changed since that one is in no backup); the newest backup is incomplete; no backup has been made in the folder yet (or the first is running); the folder has not been looked at yet since the start or since it was set (`look`, on a thread of its own); the look failed, so no complete backup is known; this build came without restic, so no backup can be known to be complete; `backup.json` could not be read at the start. Each ends "nothing is deleted for good until a backup is complete". With no backup folder set up, emptying works as before. A backup that is complete lifts it at once, and so does the next look that finds one. A folder set from the page while a library is being emptied is recorded only once that library is done (`set_folder` takes `purging` for the writer job that records it), so the next library is asked about the new folder. `fotela trash empty --apply` is not held back: it is a person at the command line, with the server stopped.

### 33.3 Files that cannot be deleted

Before, a failure to delete an original was an `Err`: the writer thread stopped there; the next start replayed up to that record, deleted again, failed again, and **the whole data directory could not be opened** (reproduced first, then changed). Now only one case is tolerated, "this one file cannot be deleted": it is noted down (`Leftover`), and thumbnails, other files and the sidecar are deleted all the same. A fence that has closed, or a sidecar that cannot be deleted, is still an `Err`.

Why the sidecar is deleted all the same: a sidecar left behind is more dangerous. The recovery after an interrupted import rereads all sidecars but replays only from `applied_seq + 1`, so a purged asset would come back into the live index, different from a rebuilt one; importing the same content again would see the old sidecar at that key and reuse the old id, and a later rebuild, replaying the purge, would delete the newly imported file. The original that is left behind is an orphan whose content has been purged: `verify` reports it, and `repair --adopt-orphans` does not take it in.

The next emptying retries those recorded in the audit files, after first confirming that no row in the index has this hash or this location, and that the file's content is still the recorded one. Files that could not be deleted during start-up recovery and rebuild also each get an audit file (actor `recovery`), so they too are retried. If an emptying meets a file that cannot be deleted and is then killed halfway, that file is recorded nowhere: `verify` can find it, and nothing retries it.

A purge now really deletes thumbnails (`DerivedStore::remove_derived`, all kinds and versions of this hash, and only in this library's cache on this machine). A thumbnail being made: after storing it, look once more whether the row is still there, and delete it if not.

### 33.4 Routes and the page

- `GET /api/v1/libraries/{slug}/trash?after=&limit=`, read permission: the timeline's items plus `trashed_at` and `kept_until`, the newest put in first, `more`, `next`.
- `/t/<id>/<side length>?trash=1`, read permission, answers **only** assets that are in the trash, `private, no-cache`. Without it the answer is 404 as before; `/o/` is always 404.
- The list of libraries gains `trashed` (a count). Putting in and restoring use the existing write API, which still does not accept `asset.purge`.
- `GET /api/admin/trash`, administrators: what emptying would remove now, `{"older_than_s", "libraries": [{"slug", "assets", "bytes", "leftovers"}], "refused"?}`, `refused` being why nothing would be (§33.2). Read in one writer job that never stops the writer.
- `POST /api/admin/trash/empty` `{"password"}`, administrators: one round of §33.2 now, of what has been in the trash 30 days or more (`trash_retention_s`), never a chosen asset and never sooner. The password is asked again and counts toward the login throttle (403 when wrong); a person whom a [sign-in service](outside-sign-in.md) signs in has signed in there again instead (403 `sign_in_again` until then); without an account or under `--no-login` it is 403 "log in to empty the trash; without a login, stop the server and run `fotela trash empty --library <slug> --apply`". 409 while another job runs or a backup holds it back (with the reason); 202 `{}` once the job has begun. This and the daily round are the only purges `serve` makes.
- A guest's file that waits for a writer and was left out is in this list, and in the count of `trashed`, only for writers of the library (`trash` and `trash_count` take `with_waiting`); a reader does not see it. Leaving a waiting file out is `asset.trash`; **restoring it makes it wait again** (`waiting` is not cleared by `asset.restore`), so it reaches the timeline and the album only when a writer lets it in ([collect-links](collect-links.md)).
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

A guest's upload (a collect link, [collect-links](collect-links.md)) is the exception to the first row of this table: it restores nothing, and content that is in the trash (or waiting, or arrives through a link that reviews) is answered `already_there` with nothing recorded, so a guest cannot take a file out of the trash or learn that it is there.

`has` gains `trashed`: a client that asks before it uploads will not upload again what the person has just deleted.

### 33.6 Costs, what was not done, what is not verified

- `SCHEMA_VERSION` 5 → 6: an existing index is rebuilt the first time it is opened, an external library's next `scan` hashes every file again, the changes feed's positions are answered 410 once, and the first pass of a watched folder restores nothing.
- Permanently deleting a chosen asset from the page, multi-select, a retention period set per library, and synchronised deletion between devices: none was done. An administrator's emptying of what is 30 days old (§33.4) came with `admin-console`. For the deferred clean-up on the backup side see §34.
- Thumbnails in another computer's cache (`FOTELA_CACHE`) are not deleted here.
- Verification (measured on 2026-11-30, macOS): the `equivalence` long run took 1159 seconds and the `follow` long run 488 seconds, and both passed; the release smoke test and the whole walk with a real browser passed. `equivalence` was run before the last few changes (those after the routes), which did not touch the index or the journal.
- The user has not used it with a real library and a phone. On Linux and Windows it runs only in CI (on every pull request); on Windows an original that is being read cannot be deleted and becomes a leftover file, which has not been tested.
- "Other requests are answered during emptying": the test counts that there are answers, which cannot prove that they fall between two batches.
- A fault in the emptying itself does not stop the server: an audit file that cannot be written or listed is `Rejected` (nothing is deleted, try again the next day), a failure to write the ending only warns, and a position in a record that does not follow the rules is skipped; a fence that has closed, or a failure to write the journal, still stops the writer thread as before (found in review and changed, with a test).
- The location of a leftover file is later used by an import of the same content, and that import is killed after the rename and before the sidecar is written: the retry will delete it as a leftover. Importing again brings it back (the source file of `import` is still there; upload and watched folders do not accept purged content). Accepted.

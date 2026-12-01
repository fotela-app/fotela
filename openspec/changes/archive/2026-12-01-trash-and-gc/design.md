# Design

## Context

- **Built already.** `asset.trashed_at` is set from the record's `ts`, the first one winning; a restore clears it and keeps tags, albums and edits. The timeline, `/t/` and `/o/` leave trashed assets out (`PrimaryBlob::read`). `asset_timeline` starts with `(library_id, trashed_at, …)`. A purge record names the asset's hashes, which go into `purged`. The write route takes `asset.trash` and `asset.restore` and refuses `asset.purge` (`parse_op`).
- **`delete_asset_files` (`ops.rs`) removes blobs and sidecars only.** Design 6.5 says thumbnails too. `DerivedStore` can only put and get; its entries are `derived/<slug>/<kind>/<hh>/<hash>` with the kind naming size, version and orientation, so they are per library.
- **A failed removal is an `Err`** inside the index transaction of `submit_part`, after the append: the writer stops for good. At the next start `replay` meets the record, calls `finish_purge`, fails the same way, and the open fails. Reproduced on 2026-11-30 by the first task: `submit` failed with the removal's error, and so did the next open.
- **A lingering sidecar is dangerous.** Recovery after an interrupted import re-reads every sidecar and replays only from `applied_seq + 1`, so a purged asset whose sidecar stayed would return to the live index and not to a rebuilt one. And an import of the same content finds the sidecar at its key and adopts its asset id; a later rebuild replays the purge, `finish_purge` sees the same id, and deletes the file that was imported again.
- **An orphan with purged content is safe.** `verify` reports it and `repair --adopt-orphans` refuses it.
- **Re-adding.** `import_batch` answers `Duplicate` for any content in the index, trashed or not. An upload that states a known hash is answered in the handler (`create_inner`) and never reaches the writer. `watch_seen` is a cache, empty after a rebuild. `scan` has its own code and meets every file every time.
- `MetaStore` has `put_doc`, `get_doc`, `delete_doc` and no listing.

## Goals / Non-Goals

**Goals:** a mistaken delete can be undone for at least 30 days; after emptying, fotela holds nothing of the asset and `verify` agrees; no file that cannot be removed stops the server or an open.

**Non-Goals:** as "Out of scope" in the proposal; a retention per library; undo of a purge; removing thumbnails from a cache folder another computer uses (`FOTELA_CACHE`).

## Decisions

Agreed with the user on 2026-11-30: 1 to 5, and that there is a run document (6).

**1. Off unless asked.** `serve --empty-trash` empties one minute after start and then daily; without it only a person empties. 30 days is a minimum. No backup exists and no restore has been tried, so nothing is destroyed unattended by default.

**2. The page trashes, shows and restores.** Deleting for good stays on the command line.

**3. Every path restores** except `scan`. The restore is one `asset.restore` for the batch, recorded on the writer thread after the batch's index transaction, and only for assets that are in the trash then (a restore of one that is not would stamp the changes feed for nothing). Actors: `import`, `upload`, `watch`; a known-hash upload uses the account's actor. Any file of an asset restores it. A crash between the batch and the restore leaves the asset trashed; importing again restores it, and an upload's state file is removed only after the restore.

**4. A watched folder restores only newly seen files.** See 9.

**5. `has` gains `trashed`.** Content that is in the trash is in `trashed` and not in `missing`; content both purged and in the trash stays in `purged`, as today. A client that asks first sends nothing it was told is trashed.

**6. One document per run**, `meta/<slug>/trash/<ULID>.json`, written before anything is removed and rewritten once when the run ends; a finished one is never rewritten. Fields: `v` 1, `run_id`, `actor`, `older_than_s`, `started`, `planned` (`asset_id`, `trashed_at`, `bytes`), and when it ends `outcome`: `finished`, `purged` (ids), `kept` (ids no longer trashed or old enough), `leftovers` (`asset_id`, `content_hash`, `locator`, `reason`). A run with nothing to do writes none. One without `outcome` is a run that died; the journal says which of its assets were purged. The index never reads them. `MetaStore` gains `list_docs(scope, folder)`. Not one growing document: an audit that rewrites its own past is a weaker one.

**7. A blob that cannot be removed is left behind; the sidecar goes all the same.** Only an IO error of removing that one blob is tolerated; `Fenced`, a sidecar that cannot be removed and everything else stays an `Err`. `delete_asset_files` returns the leftovers, live and in replay alike. What is left is an orphan whose hash is in `purged`. The opposite (keep the sidecar until every blob is gone) was considered and rejected for the two reasons under "A lingering sidecar".

**8. Leftovers are retried by the next emptying**, from the run documents. One that stays is reported again but not written again, and a run with nothing but old leftovers writes no document. One is removed only when the file at the locator still hashes to the content recorded, and no row of the index has that hash or that locator: the content may have been imported again to the same path. `verify` says of an orphan named in a run document that it is the rest of a purge. What recovery or a rebuild could not remove is put on record by that open as a run of its own (actor `recovery`, nothing planned), so it is retried too. A purge made by `debug op` prints its leftovers and is found by `verify`.

**9. The marker of a watched folder.** A table `watch_baseline(dir)` in the index, outside the canonical dump and empty after a rebuild. Without a row for the folder, files are dealt with as before and nothing is restored. The row is written when a pass over a complete listing (reachable, nothing unlisted) ends with nothing waiting, deferred or failed to be recorded; a pass killed half way leaves no row. With the row, a unit that becomes ready restores when nothing was known of any of its paths: not an old file that was touched, nor one that failed before. A folder with something that can never be listed (an unreadable sub-folder) never gets the row, and restores nothing. `watch remove` forgets it. A row in `watch_seen` with an empty path would avoid the schema bump and was rejected as a disguise.

**10. The delete switch keeps a file whose content is in the trash** after the restore step, and records it as skipped with the reason; it is not an error.

**11. Selecting and purging are one writer job.** `empty_trash` plans (a read), writes the run document, then in jobs of 64 assets selects from its plan those still trashed and old enough and submits `asset.purge` for them in the same `Writer::run` closure, so the server answers others in between. The check is not in `validate_op` or `apply_record`: what a purge means does not change. Actor `trash` from the timer, `cli` from the command. Failing to write a run document (or to list them) refuses the run before anything is removed, without stopping the writer; the timer tries again the next day. Failing to write its end is a warning: the purges are in the journal. A leftover whose place the store refuses is skipped.

**12. Thumbnails go with the purge**, live and in replay: every kind under that library and hash, old versions included, before the blobs. Failing to remove one is a warning (`derived/` is a cache). A thumbnail being made at that moment is caught by `Viewer::thumbnail` looking again after it stored one, and removing it if the asset is gone.

**13. Routes.** `GET /api/v1/libraries/{slug}/trash?after=&limit=` needs a reader: timeline items plus `trashed_at` and `kept_until` (30 days later), newest first, cursor `(trashed_at, asset_id)`, `more` and `next`. `/t/<id>/<edge>?trash=1` needs a reader on the library and answers a trashed asset only, `private, no-cache`; a thumbnail is never immutable there. Libraries gain `trashed` (a count). Restoring and trashing use the write route as it is. A trashed video is not played.

**14. Commands.** `fotela trash add <asset>...` (not `trash <asset>...`: a bare id and the subcommands `list` and `empty` cannot share a place) and `fotela restore <asset>...` take asset ids of one library, and record one operation; an unknown id is refused and nothing is recorded. `--older-than` takes whole days (`0d` is everything). They run only while no server runs, as every command.

**15. The page.** Addresses `/trash/{slug}` and `/trash/{slug}/{asset_id}`. "Move to trash" in the viewer, for a writer; it goes on to the next picture and offers "Undo" in a notice. The trash screen is a grid with the date each is kept until and "Restore" for a writer; a reader sees it without. A sidebar entry with the count, and one under "More" on a phone. The entry is there for everyone who may read the library.

## Risks / Trade-offs

- **A clock that jumps forward empties early** when the timer is on. Accepted; another reason it is off.
- **`SCHEMA_VERSION` 6** costs one rebuild per index (about 20 s at 100,000 assets), one full hash of external libraries and one 410 for every follower. Nothing outside this computer uses fotela yet.
- **A leftover stays readable on disk** until it can be removed. The report, the run document and `verify` all say so.
- **A leftover's place taken by the same content again, in an import killed before its sidecar**: the retry removes it as the leftover it looks like. Importing again brings it back: only `import` takes purged content, and its source is still there.
- **A run killed after it met a file it could not remove** has that file in no record: `verify` finds it, nothing retries it.
- **On Windows an original being read cannot be removed**: it becomes a leftover and the next emptying takes it.
- **A watched folder whose index was lost** does not restore what arrived while nobody looked. The photo stays in the trash and is reported; nothing is lost before 30 days.
- **`push-to-server` and this one**: a push asks `has`, so it sends nothing that is in the trash, while `import` would restore it. Its spec needs one line when that change is taken up.

## Open Questions

None.

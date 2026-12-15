---
title: Three walkthroughs
status: current
last_reviewed: 2026-12-05
applies_to: [crates/fotela-core/src/]
---

# Three walkthroughs

## 13. Three walkthroughs

They are used to check whether the sections above leave any gap when put together.

### 13.1 Importing a HEIC Live Photo

The source directory holds `IMG_1234.HEIC` and `IMG_1234.MOV`.

1. While walking the directory, files in the same directory with the same stem (case-insensitive) are put into one group. The pairing rule at import: a group becomes a pair only when it has exactly one picture and one video of at most 5 seconds, and both are new content that the library does not have yet; in every other case each file becomes an asset of its own. Halves that were imported apart are paired afterwards with `fotela repair --pair-live-photos`, by Apple's content identifier (§23).
2. A pool of import workers (`tuning.workers`) runs `stage` on the files of the batch in parallel; for these two it gets two `content_hash` values. Whatever started the import (the `import` command, a watched folder, an upload), the writing that follows is done by one thread: the caller for `import`, the writer thread (`fotela-core/src/writer.rs`) while `serve` runs.
3. It looks in the index; neither hash exists.
4. It reads the EXIF from the staged HEIC: `DateTimeOriginal = 2019:06:12 08:31:00`, offset +08:00. The import reads metadata only and does not decode the picture (a HEIC is decoded later, by a separate program, when a thumbnail is asked for; §17).
5. The batch is full, so `sync_staged` runs and the content of both files reaches the disk.
6. The main picture is committed: `NameHint{captured: 2019-06-12T08:31:00, ext: "heic"}` gives `p:2019/06/20190612-083100-ab12cd34.heic`.
7. The video is committed: `NameHint{stem_of: the main picture's locator, ext: "mov"}` gives the same name with `.mov`. Then `sync_dirs` runs.
8. It makes the `asset_id` and writes the sidecar to `…ab12cd34.heic.json` (the example in §5.3 is this very picture).
9. The database transaction: one `asset` row, two `blob` rows, and a number of `asset_field` rows (the Exif layer). `sort_ts` is computed from the local time and the offset.

No journal record is written: the sidecar expresses that the asset exists.

### 13.2 Rebuilding after the database is deleted

1. At start-up it finds that `db/index.db` does not exist (or is stale: another cache or computer wrote since, or the schema version changed), or the user runs `fotela rebuild`. The index lives in the cache folder, which is the data directory unless `FOTELA_CACHE` says otherwise.
2. As in §8.2: list the sidecars, write the assets and the Exif layer, replay the journal from the first record (there are no checkpoints), work out the effective values, and replace the old file by rename. Both go through `put_sidecar` and `apply_record`, the same two functions live operations use.
3. The `asset_id` and the locators come from the sidecars, so every reference that albums and tags make to assets still matches.
4. Accounts and devices are not in the index at all: they are truth, in `meta/system/accounts.json`, and a rebuild neither reads nor changes them (§27).
5. Login sessions are kept by `serve` in `db/sessions.json` beside the index (hashes only, §27.4), so a restart does not log anyone out; a rebuild of the index alone does not end them, and deleting `db/` signs everyone out. Device tokens are in the account document and survive. A changes-feed position given before the rebuild is answered 410 (§31). The thumbnails are in `derived/` and stay in use if they were not deleted.

### 13.3 A crash in the middle of an import

Suppose an import of 1000 files loses power near the 300th file, with a batch size of 64.

1. The first 4 batches (256 files) have gone through all the steps of §6.2 completely and are not affected.
2. The state of the 5th batch depends on the moment the power went off:
   - Before or during `sync_staged`: nothing is at the final paths, only what is left in `.staging/`.
   - Halfway through the renames: the files already renamed are complete orphan originals, and the rest are still in `.staging/`.
   - Halfway through writing the sidecars: some have a sidecar and some are orphans.
   - After the sidecars are written and before the database transaction: all have a sidecar, and the database has none of them.
3. Restart: `.staging/` is cleared; the `.importing` marker is found and an automatic reconcile runs, adding to the index what has a sidecar but is missing from the database.
4. The user runs the same `import` command again:
   - The first 256, plus those that were reconciled: the hash exists, so they are skipped.
   - Orphan originals: the index does not know them, so they are staged as usual; `commit` reads the file that is already there, finds the same hash, returns `AlreadyPresent`, and goes on to write the sidecar, so the file becomes a proper asset.
   - The rest: imported normally.
5. When it ends, `verify` should show zero errors. If the user did not run it again, `verify` reports the orphans; nothing is silent.

---

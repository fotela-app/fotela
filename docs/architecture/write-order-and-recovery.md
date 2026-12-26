---
title: Write order and crash recovery
status: current
last_reviewed: 2026-12-04
applies_to: [crates/fotela-core/src/instance.rs, crates/fotela-core/src/import.rs, crates/fotela-core/src/ops.rs, crates/fotela-core/src/rebuild.rs, crates/fotela/tests/crash.rs]
---

# Write order and crash recovery

## 6. Write order and crash recovery

### 6.1 Principle

**The commit point is the rename of the sidecar.** Before the sidecar appears at its final location, the import never happened as far as the system is concerned. Once it appears, the asset exists, even if the database does not know about it yet.

### 6.2 The steps of importing one file

The import works in batches: a batch closes at 64 files or 256 MiB, whichever comes first (`Tuning.batch_files`, `batch_bytes`). Each batch goes through these steps in this order (`fotela-core/src/import.rs`); `import`, watched folders, uploads and [the importer from another photo service](import-sources.md) all use it. That importer does step 1 itself, beside the writer (`UploadArea::stage`), and hands the staged files to `Instance::import_staged`, which skips purged content and leaves the trash as it is.

| Step | Action | Durability guarantee |
|---|---|---|
| 1 | `stage`: stream into `.staging/`, computing `content_hash` at the same time | — |
| 2 | Look in the index: does the library already have this `content_hash`? (A watched folder or an upload also skips content in the purged set here, §6.5.) | — |
| 2a | It does, and `stat` confirms that blob is still there with the right size → drop the staged copy and follow the duplicate import flow of §6.3 | — |
| 2b | It does, but the blob is gone or has the wrong size → after step 4, use this staged copy to put it back at its original locator (`restore`), and count it as `healed` in the import report. The sidecar is not touched | Same as 4–5 |
| 3 | Sniff the type and extract metadata from the staged file, which gives the `NameHint`. This runs with step 1, on worker threads, before step 2 | — |
| 4 | `sync_staged` the whole batch: each staged file is flushed | **The content of this batch's files is on disk** |
| 5 | `commit` each one, renaming it to its final path, then `sync_dirs` once for the batch | **The directory entries are on disk** |
| 6 | `put_sidecar` each one | **Each sidecar: temporary file fsync → rename → directory fsync** |
| 7 | One database transaction writes this batch's assets, blobs and fields | The database's own durability |

Step 2 looks in the database, but earlier files of the same batch reach the database only at step 7. So the import also keeps a set of "hashes seen in this batch": when two identical files appear in one batch, the second is treated as a duplicate.

After step 7, a duplicate whose asset is in the trash is restored (an `asset.restore` operation) when it came through `fotela import`, an upload, or a file newly seen in a watched folder (§33). It comes last, so a crash before it leaves the asset in the trash and importing again restores it.

The order gives two guarantees:

- **Content reaches the disk first, and is renamed after** (step 4 before step 5). So a file at a final path either does not exist or is complete; a half-written original never carries a real name.
- **The original reaches the disk first, and the sidecar is written after** (step 5 before step 6). So where there is a sidecar, there is an original.

There is one more safeguard before step 6: **if the key to be written already holds a sidecar that can be parsed, it is not overwritten; that sidecar is written into the database instead.** This happens when the database is older than the disk (for example when only an old `db/` was restored): the index does not find the hash, but the asset does exist. Overwriting would replace the `asset_id`, and every reference to it in the journal would break.

The batches exist because a real flush to disk on macOS needs `F_FULLFSYNC`, which is slow (plan §3.10). Batching saves only the directory flushes: the originals' directory entries are flushed once per batch (`sync_dirs`), but the content of each original (`sync_staged`) and each sidecar (`put_sidecar`) is still flushed once per file. The measured flush cost is about 10 ms per file, see §15.

**On Windows the second guarantee is weaker**: directories cannot be fsynced there (`sync_dir` does nothing), so after a power cut it can happen that "the sidecar is there, but the original's directory entry is lost". `verify` then reports the original as missing, and importing the same file again puts it back through step 2b. This is a stated limitation. It is not tested and cannot be tested: the crash injection tests only simulate a killed process, and a killed process loses no directory entries, so those tests are the same on Windows. See §25.4.

### 6.3 Duplicate imports

When the library already has the `content_hash`:

- No blob is written, and no new asset is made. The import report counts it as a duplicate.
- The sidecar is not changed. The only commands that rewrite an existing sidecar are `reextract` (§21), a merge (§23) and `scan` for a file that moved (§24).
- If the asset is in the trash, it is restored, except for a file a watched folder had before (§6.2, after step 7).
- Not built: adding facts the sidecar lacks from a second source (for example the original file name), as a new entry in `sources`. "Data a person gave" in another service (albums, favourites, descriptions) is recorded as journal operations by [the importer from another photo service](import-sources.md), which no source uses yet.

Acceptance: import the same batch of photos three times; the number of assets does not change, and the sidecar bytes do not change.

### 6.4 What each crash point leaves, and how it is handled

| Crash in | State on disk | Handling |
|---|---|---|
| Steps 1–4 | Leftovers in `.staging/`, nothing at the final path | `.staging/` is cleared at start |
| After step 5, before 6 | A complete original at the final path, with no sidecar (**an orphan original**) | Running the same import again heals it: `commit` finds the target exists with the same content, returns it with `already_present`, and the flow goes on to write the sidecar. Without a new run, `verify` reports the orphan, and `repair --adopt-orphans` can adopt it. An upload is adopted without asking (below) |
| After step 6, before 7 | A sidecar exists, the database lacks it | Reconciled automatically at start, see below |
| In the middle of step 7 | The database transaction is rolled back | As above |

**Automatic reconciliation**: when an import starts, it creates a `.importing` marker file under `meta/<slug>/`, and deletes it when it ends normally. If the marker is still there when the writer starts, the writer writes every sidecar of that library into the database again (each write is an idempotent overwrite, so a sidecar that was rewritten is brought up to date too), and then deletes the marker. This step does not replay the journal.

**Sidecars that come back from a backup** (§34.6) are of assets the index has forgotten, and the journal records about them were skipped when it was rebuilt, so writing the sidecars into the database is not enough. `meta/<slug>/.returning` is created before the first of them is written and deleted when the index was built again; a writer that finds it at the start rebuilds the index.

**What the writer does at every start** (`Instance::recover`, after the lock, the probe and the new index epoch of §29), in order: clear the staging area (uploads' `u-` files are kept); cut off a torn journal tail and clear temporary files; if there is a `.merging` marker, finish the unfinished merge (§23; a full rebuild always follows); rebuild everything when there is a `.returning` marker, or when the database is missing, damaged or of another version, its set of libraries does not match the disk, its applied sequence number is past the end of the journal, or the index epoch (§29.3) or, in lease mode, the lease epoch (§29.9) says it is not the index the last writer kept up to date; otherwise reconcile (if there is a marker), then replay the journal records the database has not applied yet. Files of purged assets that could not be removed are then recorded in a trash run document of their own (§33). `fotela repair` with no flag does only these things and reports what it did.

**Orphan originals are not adopted automatically.** Only an explicit `repair --adopt-orphans`, or an administrator who puts back what a look found (§34.6), deals with them, and it skips files whose content hash is in the "purged set" (see §6.5). The reason: automatic adoption could bring back a photo the user just deleted that was not yet fully removed. Adoption has two limits: it does not know the original file name, and it does no pairing, so a Live Photo pair is adopted as two assets. So when the import can be run again, run the import again.

The one exception is an upload (§30): its state file records the content hash before anything moves and is removed only after the sidecars and the index, so `Instance::adopt_upload` (run by the upload sweep) can tell that an original without a sidecar is that upload's, and gives it the sidecar the import would have written.

### 6.5 Journal appends and purges

**Recording a group of user operations** (`Instance::submit_group`, `fotela-core/src/ops.rs`; the only way an operation reaches the journal; `submit` is its one-item case; grouping is in §22)

1. Open one database transaction. In it, check each operation, assign its `seq`, and apply it (`apply_record`, which also updates the library's `applied_seq`). Nothing is committed yet.
2. Append the group's records to the current segment in one write, and fsync once (`journal_append`). From here the operations have happened.
3. Commit the transaction.
4. Confirm success to the caller.

A group that would overfill the current segment is recorded in as many parts as the segments it spans, each part with its own transaction and append. Nothing is visible in the index that is not in the journal first: when the append fails, the transaction is rolled back. A crash between 2 and 3: at start, the records with `seq > applied_seq` are replayed. So applying any operation must be idempotent.

**Purging an asset** (its time in the trash is up, or the user empties the trash now; §33). It goes through the same steps, with the files deleted between the append and the commit:

1. Append `asset.purge`, carrying the `content_hash` of every blob of the asset. (Its application, in the still open transaction, deletes the asset's rows and records the hashes in the "purged set".)
2. Delete what was derived from it under `derived/`. One that cannot be deleted is only a warning.
3. Delete the blobs. One that cannot be deleted is left and recorded; this is not a failure (§33.3). In an external library the files are never deleted (§24).
4. Delete the sidecar, even if a blob was not deleted, and the stub sidecars of assets merged into it.
5. Commit the transaction.

A crash after any step: this `asset.purge` has not yet been applied by the database, so when the next start replays it, the asset's row is still in the database. The replay uses that row only as a hint of "where to look": it reads the sidecar at that key, **confirms that its `asset_id` is the asset being purged**, deletes the remaining files at the locators the sidecar lists, and then applies the record. If the sidecar is not there, or belongs to another asset, it deletes nothing. This check guards against a database that is older than the disk: when the same file is purged and then imported again, the new asset lands at the same path and the same key. A full rebuild works the same way (the sidecar is still there, so the row gets built). Blobs are deleted before the sidecar so that no orphan original is made.

`fotela import` of the same file after a purge is allowed, and gives a new asset. Everything that brings content in without a person choosing that file skips content in the "purged set": orphan adoption, `scan` of an external library, and watched folders; an upload of it is refused (`422`), and `has` lists it as purged. The set is a function of the journal, and it does not shrink when a file is imported again.

---


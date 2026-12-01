# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Rewritten 2026-11-30 after the code was read again and the shape agreed with the user. The user approved the design the same day, with the three decisions asked for below; nothing is built yet.

## Why

The journal has `asset.trash`, `asset.restore` and `asset.purge`, but a person can reach them only through `fotela debug op` or a hand-written request, nothing shows the trash, and nothing empties it. Plan 3.16: deleting goes to a trash first and the trash empties after 30 days. Three things in the code stand in the way: a purge leaves the thumbnails, a file that cannot be deleted stops the writer and then the next start, and content in the trash counts as "already have", so adding a photo again leaves it on its way out.

## What Changes

- `fotela trash add <asset>...`, `fotela restore <asset>...`, `fotela trash list`, `fotela trash empty [--older-than 30d] [--apply]` (dry run by default), all with `--library` and `--json`.
- Emptying purges what is in the trash and old enough, checked again on the writer thread, and removes originals, sidecars and thumbnails. `serve --empty-trash` runs it daily; without the flag `serve` never empties.
- A file that cannot be removed is recorded and tried again; it no longer stops the writer or the next start.
- Each emptying writes a document under `meta/<slug>/trash/`, before it removes anything and again when it ends.
- `GET /api/v1/libraries/{slug}/trash`; thumbnails of trashed assets at `/t/<id>/<edge>?trash=1`; the list of libraries says how many assets are in the trash. `/o/` stays 404 for them, and the write route still refuses `asset.purge`.
- The page: a delete button in the viewer, and a trash screen that lists, shows and restores.
- Adding trashed content again restores it: `import`, uploads, and files newly seen in a watched folder. `scan` never restores. A watched folder with the delete switch keeps a file whose content is in the trash. `has` lists trashed content.

Out of scope:

- Deleting for good in the page, with the typed "delete" the user chose on 2026-11-30: a later change, which must replace "Nothing is destroyed through the route".
- Selecting many assets (`web-organise`).
- Carrying deletions to and from devices (`delete-sync`, fotela#156). This change deletes nothing outside the data directory.
- The delayed clean-up on the backup side (`backup-local-directory`, `backup-remote-backends`).
- Changing what `asset.trash`, `asset.restore` and `asset.purge` mean.

design.md section 11 (the frozen on-disk format): not touched. The operations, the purge order and the sidecars stay as they are. `meta/<slug>/trash/<run>.json` is a new kind of document, truth, never read by the index; from its first release it only grows.

Approved by the user on 2026-11-30 (standing rules it comes near):

- **"`serve` writes five things only" gains a sixth, with `--empty-trash` only:** originals, sidecars and thumbnails of expired trash are removed, and the run documents written, through the writer thread. "No route purges" stays true.
- **`SCHEMA_VERSION` 5 to 6** for the watched-folder marker: every index is rebuilt once, the next `scan` of an external library hashes its files again, and every changes-feed position is answered 410 once.
- **The layout of the run documents** (design decision 6).

## Capabilities

### New Capabilities

- `trash`: how an asset is deleted, kept for a while, restored or finally removed.

### Modified Capabilities

- `upload`: content in the trash is restored by an upload, and named by the hash query.
- `watch-folder`: which files restore, and what the delete switch leaves.

## Impact

- `fotela-protocol`: the run document, with a golden test.
- `fotela-store`: list documents of a library; remove the thumbnails of one content.
- `fotela-index`: trash queries, the marker table, `SCHEMA_VERSION`.
- `fotela-core`: `ops.rs`, `rebuild.rs` (deletion that fails), `import.rs`, `watch/`, a new `trash.rs`, `view.rs`.
- `crates/fotela`: `main.rs`, `serve.rs`, `interface.rs`, `upload.rs`, tests.
- `web/`: viewer, trash screen, two addresses, the walk.
- No new dependency or licence.

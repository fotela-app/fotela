# Design

## Context

Every operation this change needs is already in the journal and goes through `Instance::submit_group` (design §22, `docs/architecture/serve-writes.md`). `POST /api/v1/libraries/{slug}/ops` takes one operation per request; the writer thread groups requests that are queued together into one flush. The list operations (`tag.add`, `tag.remove`, `favorite.set`, `album.add`, `album.remove`, `asset.trash`, `asset.restore`) carry `assets: [...]`; `index::validate_op` refuses the whole operation if any one asset does not exist in the library (following merge aliases). `field.set` and `field.clear` take one asset.

The index already has `asset.favorite`, `tag` and `asset_tag`, `album` and `album_asset`; `index::asset_detail` gives an asset's tags and album ids. No query lists albums or tags, or the assets of one. The page (`web/`, design §32) shows the dated timeline by month (`Dated.tsx`), the undated timeline as one cursor list (`Undated.tsx`), the viewer, and the trash; its only writes are `asset.trash` and `asset.restore` of one asset (`useTrashOp` in `web/src/api/queries.ts`). The canvas (`docs/design.md`'s link, page "2. Screens") draws the selection bar, Albums, Album and the phone's albums tab.

## Goals / Non-Goals

**Goals:**

- Plan P2a's criterion: 5,000 assets changed in one action, with progress, while the page and the server keep answering.
- No operation is ever recorded twice by the page: a retry of a chunk is the same chunk.
- After any change the page shows what a reload would show.

**Non-Goals:**

- Archive, a chosen cover, downloading a selection, editing place, setting the capture time of many assets.
- Rules and the review queue (`web-review-queue`); upload; sharing; several writers per library (`share-albums`).
- Undo beyond the inverse operation.

## Decisions

**D1. A batch is recorded as one list operation per chunk of at most 1,000 assets** (user, 2026-12-02, over one record per asset). A 5,000-asset tag is five records of about 29 KB each, not 5,000 of 180 bytes: the journal, rebuild and backups stay small, and the 100,000-record idempotency window (`Tuning::op_window`) is not eaten. The cost is a route with its own rule (D2). `MAX_BATCH = 1000` on both sides.

**D2. `POST /api/v1/libraries/{slug}/batch` leaves out what no longer exists.** Body: the same shape as `/ops`, `{"op_id", "op", "args"}`, with `op` one of the seven list operations and `args.assets` 1 to 1,000 ids (repeats are one). On the writer thread (`Writer::run` → `Instance::submit_batch`):

1. `op_id` already recorded in this library → answer it as a duplicate (`seq`, `"duplicate": true`); nothing is appended.
2. The assets the library does not have now (after following aliases) are removed from the operation and named in `left_out`, in the order they were given.
3. Nothing left → nothing recorded, no `seq`. Otherwise the operation with the remaining assets goes through `submit_group` as one item with the given `op_id`; a refusal (no such album, a bad tag) is 400 as on `/ops`.

Answer 200: `{"op_id", "seq"?, "duplicate", "left_out": [...]}`. On a duplicate, `left_out` is worked out again against the library as it is now (the record does not keep what was asked for); an asset purged between the first try and the retry is then named although the record has it. That case needs a purge inside a retry's few seconds and changes nothing in the library; it is written down, not handled. `/ops` keeps its contract unchanged (an app may rely on "a missing asset is 400").

Writer failures go through `fail_stop` as on `/ops`. `asset.purge`, `field.*` and the album operations other than add and remove are 400 here.

**D3. The page makes each chunk's `op_id` once.** A batch is split into chunks of 1,000 in the order of the selection; each chunk gets a ULID (`opId()`) when the batch starts. Chunks are sent one after another. A chunk whose request fails without an answer, or with 5xx or 503, is sent again with the same `op_id` up to three times (1 s, 2 s, 4 s); a 400 or a fourth failure stops the batch, and the bar says how many were changed and offers "Try again", which resends the remaining chunks with their same ids. Nothing is kept across a reload: a reloaded page shows what was recorded, and the person starts again (every list operation is idempotent in effect, so a person's second try changes nothing twice in the index; it does add records).

This replaces the draft's "op_id derived from the batch id and the asset": a page on plain http has no `crypto.subtle` to hash with, and minting once then resending the same body is what `useTrashOp` already does.

**D4. Progress and the end.** The bar shows "Tagging 3,000 of 5,000" (by assets in the chunks answered). At the end: "Tagged 4,998" and, when `left_out` is not empty, "2 were not changed: they are no longer in the library", with their file names where the page has them. The selection is cleared after a batch that reached its end; after a stopped batch it stays.

**D5. Reads for collections.** One route for one page of a collection and one for all its ids, the collection named by exactly one filter: `album=<album_id>`, `tag=<name>` (matched case-folded, as the index stores it), `favorite=1`, or `undated=1`.

- `GET /api/v1/libraries/{slug}/assets?<filter>&after=&limit=` → `{"items", "more", "next"?}`, items as in the timeline, without trashed assets. Order: dated before undated; the dated by wall-clock capture time descending (`captured_local`, as months and day headings are), the undated by `sort_ts` descending (their import time), then `asset_id` ascending. Cursor `"d.<captured_local>.<asset_id>"` or `"u.<sort_ts>.<asset_id>"`; a page may end in the dated part and the next start in the undated. Limit as the timeline (default 200, at most `MAX_PAGE` 500).
- `GET /api/v1/libraries/{slug}/assets/ids?<filter>` → `{"ids": [...]}`, every id in the same order, unpaged (the main dated timeline is not a filter; the page offers no select-all there).
- An album that does not exist in this library is 404; a tag that no asset carries is an empty page. Zero or two filters are 400.

The filter, not a route per kind, so that P2a's search can add filters to the same route later.

**D6. Albums and tags lists.** `GET /api/v1/libraries/{slug}/albums` → `{"albums": [{"album_id", "title", "count", "cover"?}]}`, ordered by title case-folded, then `album_id`; `count` without trashed assets; `cover` is the item (timeline shape) of the album's first asset in collection order, left out when the album has none. `GET /api/v1/libraries/{slug}/tags` → `{"tags": [{"name", "count"}]}`, tags with at least one asset that is not trashed, ordered by the folded name. Both `Reader(Slug)`, `no-store`.

**D7. `favorite` on timeline items.** `TimelineItem` gains `favorite: bool`, serialised only when true (as `live_video`): the timeline, a month, the trash, collections and album covers. Version 1 answers can grow (app-interface), so no client breaks.

**D8. Two indexes, `SCHEMA_VERSION` 8.** `CREATE INDEX asset_tag_tag ON asset_tag (tag_id, asset_id)` (a tag's assets; the primary key starts with the asset) and `CREATE INDEX asset_favorite ON asset (library_id, captured_local DESC, sort_ts DESC, asset_id) WHERE favorite = 1 AND trashed_at IS NULL`. An album's assets come by `album_asset`'s primary key. The index rebuilds itself on first open, as with every bump; that costs what 6 → 7 cost (`docs/architecture/index.md` §7.2): an external library's next `scan` hashes every file again, and change-feed positions given before are answered 410 once. No client but the page reads the feed yet.

No line cap exists in the journal (`fotela-protocol`, `fotela-store`); a 1,000-asset record (about 29 KB) is the largest yet written, so brief 04 tests that `verify` and a rebuild pass after one.

**D9. Albums belong here, with one writer per library** (user, 2026-12-02). Creating, renaming, deleting an album and adding or removing assets are the existing operations; `album_id` is a ULID the page makes. Who may change an album is today's rule: whoever may write the library. `share-albums` keeps several writers and D22's rules; its proposal says so.

**D10. Selection.** Selection belongs to one view (the dated timeline, No date, an album, a tag, Favourites) and is cleared on leaving it. Only accounts that may write the library see it. Ways in:

- a check on each tile (shown on hover and focus, always while anything is selected); while anything is selected, a click on a tile toggles it instead of opening it;
- Shift-click selects from the last toggled tile to this one; in the dated timeline a range crossing months that are not loaded loads them first;
- a check beside each day heading selects or clears that day;
- on touch, a long press (500 ms) on a tile starts a selection with that tile;
- keys: x toggles the focused tile; Space does too while anything is selected, and otherwise opens it as today (the existing keyboard requirement); Enter always opens; Shift+arrow moves and extends the range; Esc clears; Ctrl/Cmd+A selects every asset of the view, through the ids route (D5), everywhere but the dated timeline (user, 2026-12-02).

**D11. The bar.** While anything is selected the top bar is replaced by "N selected" with Clear, Add to album, Favourite, Tag, Move to trash; in an album also Remove from album, in a tag also Remove tag. Favourite sets `favorite.set` true; it reads Unfavourite and sets false when every selected asset is known to be a favourite (its item is loaded and says so), and always in the Favourites view. After Ctrl/Cmd+A elsewhere the page holds ids without flags, so it reads Favourite. Tag opens a dialog: a name (with the library's tags offered as you type) and Add or Remove. Add to album opens a dialog listing the albums and "New album" (a title; the album is created through `/ops`, then filled through the batch route). Move to trash asks nothing (the trash keeps them 30 days) and the assets leave the view. Nothing appears that does not work (design §32).

**D12. Screens.** Albums (a grid of covers with title and count, New album), an album (its assets in justified rows with day headings, title, Rename, Delete with a confirmation that says the photos stay), Tags (names with counts), a tag, Favourites. Addresses `/albums/{slug}`, `/albums/{slug}/{album_id}`, `/albums/{slug}/{album_id}/{asset_id}`, `/tags/{slug}`, `/tag/{slug}` and `/tag/{slug}/{asset_id}` (the tag in the search parameter `name`, since a tag is any 1 to 256 bytes, `/` and `%` included), `/favorites/{slug}`, `/favorites/{slug}/{asset_id}`, each in `web/src/paths.json` and the server's `PAGE_PATHS`. Side bar and rail: Photos, Albums, Favourites, Tags, then No date and Trash. Phone tabs: Photos, Albums, More; More lists Favourites and Tags. The collection grid is the undated grid made general: a cursor list in justified rows, with day headings for dated assets and one "No date" group after them.

**D13. The viewer.** Opened from a collection it steps through that collection. For a writer: Favourite (a toggle), Add to album (the same dialog), and in the details tags (remove one, add one) and Edit for title, description and capture time (`field.set`, or `field.clear` for an emptied text). The capture time is edited as local date and time; the offset the asset had is kept. Each is one operation through `/ops` with an `op_id` made at the press and kept until it is answered, as `useTrashOp`.

**D14. What a reload would show.** After a single operation, and once when a batch ends or stops (never per chunk: a hundred chunks must not re-read every loaded month a hundred times, nor move what is on screen), the page invalidates the timeline caches (`["timeline", slug]`), collections, albums, tags, the libraries (counts) and the details of the assets it changed. Per chunk only the progress changes. An asset trashed from the viewer is taken out of the pages it is in at once, as today.

**D15. Tests.** Real binary: the batch route at 5,000 assets in five chunks with a lost answer resent (the journal holds five records), a purged asset left out and named, a duplicate, the refusals; each read route; `what_each_route_needs_is_exactly_this`. vitest: the batch runner (chunks, retries, stop, resume), selection, the bar, each screen. Walk (`--only organise`): a library of 5,200 made-up photos (`makeLarge`, about 3% undated): select the newest tile, jump to the oldest month, Shift-click its last tile (every dated photo, over 5,000, across months not loaded), Favourite, with one chunk's answer dropped so that it is resent; the journal holds one record per chunk; Favourites then counts them, and Ctrl/Cmd+A there selects them all. On the small sample library: 20 selected into a new album, then a reload that shows the same.

## Risks / Trade-offs

- [A batch of 100,000 (Ctrl/Cmd+A in a large album)] → a hundred sequential requests; progress shows, nothing stalls, and each request is one flush. No cap.
- [`left_out` on a duplicate may name an asset the record holds (D2)] → written down; the library is right either way.
- [Selection state lost on reload mid-batch] → the page re-reads; what was recorded is shown; the rest is the person's to repeat.
- [The dated timeline's Shift-range across unloaded months] → loads month by month; a range over years takes a moment and shows it.

## Migration Plan

`SCHEMA_VERSION` 8: an existing index is rebuilt from sidecars and journal on first open, as for every bump. No on-disk format change.

## Open Questions

None.

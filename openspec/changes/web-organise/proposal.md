# Proposal

> Drafted 2026-11-26; premise checked against the code and scope agreed with the user on 2026-12-02 (`/team-build web-organise`, phase 1). The decisions are in `design.md`.

## Why

Plan P2a (browse, organise, albums): a person can select photos in the page and change many at once, and can browse albums, tags and favourites. Criterion: organising 5,000 assets in one action without stalls or double recording. Today the server records every operation this needs (`tag.add|remove`, `favorite.set`, `album.create|rename|delete|add|remove`, `field.set|clear`, `asset.trash|restore`), but the page sends only `asset.trash` and `asset.restore` for one asset at a time, and nothing reads albums, tags or favourites back except an asset's own detail.

What the draft of 2026-11-26 assumed and the code does not hold:

- The list operations already take many assets in one record, so a batch of 5,000 is a handful of records, not 5,000.
- A list operation is refused whole when any one of its assets does not exist, so "change the others and report that one" needs a route of its own.
- The album read paths were to come from `share-albums`; they do not exist, and plan §3.0 and P2a put them here. They are built here, with today's one writer per library; `share-albums` keeps only the household half (several writers per library, D22's rules).

## What Changes

- **A batch route**, `POST /api/v1/libraries/{slug}/batch`: one list operation on up to 1,000 assets; assets that no longer exist are left out and named in the answer, the rest is recorded as one operation. The page sends larger selections in chunks, each with its own `op_id`, made once and sent again unchanged on a retry.
- **Reads**: the albums of a library (title, count, cover); the tags of a library (name, count); one page of the assets of an album, a tag, the favourites or the undated, and all their ids at once (for select all); a `favorite` flag on every timeline item.
- **Selection in the page**: a tile's check, Shift-click and Shift+arrow for a range, a whole day, long-press on touch, Space or x, Esc, Ctrl/Cmd+A everywhere but the main timeline.
- **A selection bar**: add to album (an existing one or a new one), favourite and unfavourite, add and remove a tag, move to trash; progress while it runs, and at the end how many changed and which were not.
- **Screens**: Albums, an album (rename, delete, remove from album), Tags, a tag, Favourites, each reachable from the side bar, the rail and the phone's More.
- **The viewer**: favourite, add to album, tags, and editing title, description and capture time.

Out of scope (decided 2026-12-02):

- Archive and choosing an album's cover: each needs a new journal operation, an addition to the frozen format (design §11). The cover is the album's newest photo.
- Downloading a selection.
- Editing place; setting the capture time of many assets at once.
- Rules and the review queue (`web-review-queue`), upload, sharing, several writers per library (`share-albums`).
- Undo beyond what the inverse operation gives.

design §11 (the frozen on-disk format): not touched. Only existing operations are recorded; the batch route records the same records `/ops` would.

## Capabilities

### New Capabilities

- `organising`: selecting assets in the page, changing many at once, and browsing albums, tags and favourites.

### Modified Capabilities

- `write-api`: the batch route.
- `app-interface`: the album, tag, favourite and undated reads, the ids read, and `favorite` on items.

## Impact

- `crates/fotela-index/src/schema.sql`, `lib.rs` (`SCHEMA_VERSION` 7 → 8: two indexes), `query.rs`: the reads.
- `crates/fotela-core/src/view.rs`, `ops.rs`: the viewer's reads, `Instance::submit_batch`.
- `crates/fotela/src/serve.rs`, `interface.rs`: seven routes, each in `table()` and in `what_each_route_needs_is_exactly_this`.
- `web/src/`: the api layer, selection, the bar, the grids, five screens, the viewer.
- Tests: the real binary (a 5,000-asset batch, a lost answer, a purged asset), vitest, a browser walk.

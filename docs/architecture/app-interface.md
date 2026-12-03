---
title: The version 1 interface
status: current
last_reviewed: 2026-12-02
applies_to: [crates/fotela/src/interface.rs, crates/fotela-core/src/changes.rs, crates/fotela-core/src/detail.rs, crates/fotela-core/src/view.rs, crates/fotela-index/src/feed.rs, crates/fotela-index/src/query.rs]
---

# The version 1 interface

What a client may rely on, written for someone outside this repository, is [the app contract](../reference/app-contract.md); this doc is how it works inside.

Design §31, OpenSpec `app-interface`. Routes under `/api/v1` for clients that do not ship with the server (phone apps, a page served from elsewhere): what has an address here has no other; what is read has shapes of its own (`crates/fotela/src/interface.rs`: always an object, nothing is ever `null`, pages say `more` and `next`; each library says `level` and `uploads`); `GET /api/v1` (what is supported, no session), `GET /api/v1/assets/{asset_id}` (`Viewer::asset`, `fotela-core/src/detail.rs`) and `GET /api/v1/libraries/{slug}/changes` (`Viewer::changes`, `changes.rs`). Within a version things are only added; the promise starts with the first app release or the first page deployed outside the server. The feed carries states ("this asset now looks like this", "gone"), not journal records, because an import writes none. A position is `<open_id>.<stamp>.<view>`: it survives a restart, and is answered 410 (`start_over`) after a rebuild, a merge, an index put back from an older copy, or a change of `THUMB_VERSION` or of which decoders work (`feed_view`, computed once when `serve` starts). Everything in one answer comes from one read transaction. `version_1_answers_have_exactly_these_fields` (`crates/fotela/tests/app_interface.rs`) pins every answer; `fotela-core/tests/follow.rs` is the property test (following the feed equals reading everything). The page uses these routes where they exist; setup, accounts, time zones, the password, the watched-folder listing and backup have only unversioned ones (`/api/…`), which are not part of the promise.

## 31. The interface for clients that do not ship with the server

OpenSpec change `app-interface` (D1 to D12 are the approaches decided and their reasons, and the security review). The page of §32 uses the routes here.

### 31.1 Why not the journal position

To answer "what changed since last time", the journal is not enough: an import writes only a sidecar and no journal record, so photos that arrive by upload, watched folder or scan never appear in it; and an old client cannot understand operations added later. So what is given is a **state**: "this asset (album) now looks like this", or "gone".

### 31.2 Stamping

Each library has a counter. Each time `put_sidecar` and `apply_record` touch an asset or an album, they stamp it with the next number in the same transaction. Nothing else stamps. `crates/fotela-index/src/feed.rs`, three tables, none of them in the canonical dump (a rebuild stamps in a different order than live):

- `feed_head (library_id, rev)`: the last stamp of this library. It is kept per library, so that a position does not leak whether a library the person has no access to had any activity.
- `feed_change (library_id, kind, id, rev)`: the latest stamp of each asset (0) and album (1); when the thing is gone the row stays, and "gone" is said from it.
- `feed_open (n, library_id, open_id, first_rev)`: for each exclusive open, one row per library; `open_id` is a random ULID, one for each library (not from `Env.ids`), and `first_rev` is the first stamp of this open.

A stub is stamped on the absorbed id; an operation is stamped on the kept asset through the alias; when an album is deleted, the assets in it are stamped first (they no longer belong to it, and the cascading delete would not say so). An operation with no effect (a nonexistent album, an album created twice, an asset already gone) does not stamp; setting the same value again does. A sidecar rejected for a duplicate asset id does not stamp.

### 31.3 Whether a position can still be used

A position holds an `open_id` and a stamp. It can still be used if this index knows that open, and the stamp does not exceed where that open got to in this index (the `first_rev` of the next open − 1; for the latest open, `feed_head`). So:

- a restart does not affect a position (the index epoch changes at every open, so it cannot be used as the position);
- a rebuild produces a new file that knows none of the old `open_id`s; a merge needs a rebuild, so the same holds;
- if the index file is replaced by an older copy, or the last few transactions are lost, the positions given after that are not mistaken: either that open is not known, or the stamp is out of range.

The `feed_open` row is written before recovery rereads sidecars and fills in the journal (`Instance::open_feeds`), and once more after a rebuild; when a library is created a row is written for the new library. A read-only open does not write.

**Cost**: the feed's tables came with a schema bump, which rebuilds existing indexes at the first open and empties `external_seen` and `watch_seen` with them (the next `scan` of an external library hashes every file again); every later bump does the same. If an import crashes halfway, the next start rereads all sidecars and the whole library is stamped again with new stamps, so a client reads once more, but never wrongly. The rebuild got slower (measured 2026-11-30, same Mac, release, one measurement each): 100,000 assets plus 100,000 records 17.2 → 19.6 seconds, with 1,000,000 records 29.3 → 38.9 seconds, still within the one minute of §8.2.

### 31.4 Reading it out

`Viewer::asset` (`fotela-core/src/detail.rs`) gives everything of one asset: every field of a timeline entry, with the same names and meanings (`id`, `captured`, `mime`, `duration_ms`, `name`, `live_video`, `thumb`, `version`), and in addition `copy` (`true` when a full-size JPEG copy can be made of the primary file, absent otherwise: HEIC with a working decoder, DNG with the RAW helper), `captured_offset_min`, `sort_ts`, `imported_at`, `width`, `height`, `orientation`, `gps`, `camera_make`, `camera_model`, `title`, `description`, `favorite`, `trashed_at`, `tags`, `albums` (album ids) and `files` (`role`, `mime`, `size`, `content_hash`, `name`). A field that is not known is absent, not written as `null`; locators and sidecar keys are never given. An asset in the trash is given as well, with `trashed_at`. A merged id gives the kept one. An asset with no primary file (its content belongs to another asset) is treated as absent. Lens and exposure are not recorded, so they are not there.

`Viewer::changes` (`changes.rs`) gives one page: `changes`, `more`, and the position to ask with next (called `next` in the JSON). Each item is `{"kind": "asset"|"album", "id", "asset"|"album": …}` or `{"kind", "id", "gone": true}`; an asset has the shape above, and an album is `id` and `title`. Without a position it lists from the start and skips what is gone; the position at the end of that list, asked again, gives the changes after it, with no gap between. A page has at most 500 items. **Everything in one answer comes from one read transaction**: the writer thread commits on another connection at the same time, and without this something would be missed.

A position is `<open_id>.<stamp>.<view>`, and the client does not parse it. `view` is `feed_view()`: `THUMB_VERSION` plus whether each of the three decoders (HEIC, RAW, video) works, computed once when `serve` starts. `thumb` and `version` change with them, and nobody stamps then, so a position with a different `view` cannot be used. It is not kept in the index: only `serve` tries the decoders.

Verification: `fotela-core/tests/follow.rs` imports, operates, purges, merges, restarts and loses the index at random, lets a client follow with random page sizes, and compares at the same time with the result of "reading everything without the feed" (the asset table, the album table, plus `Viewer::asset`); another test has a writer that writes without stopping while a client follows beside it. Removing any one place that stamps makes the first one fail; removing that read transaction made the second one fail in four runs out of six (measured 2026-11-30).

### 31.5 Routes

| Route | Needs | Answered by |
|---|---|---|
| `GET /api/v1` | nothing | New: the versions supported, the limit of a page, the features; it does not say the software version, the libraries or the accounts |
| `GET /api/v1/session` | nothing | New: who is asking (session or token); with nobody logged in there is no `account` |
| `POST /api/v1/session`, `DELETE /api/v1/session` | nothing, session | Log in, log out |
| `POST /api/v1/devices` | nothing (page or device) | Log in as a device and get a token |
| `GET /api/v1/devices` | session | New: a device never used has no `last_used` |
| `DELETE /api/v1/devices/{device_id}` | session | Revoke a device |
| `GET /api/v1/libraries` | session | New: `{"libraries": […]}`, each library has `library_id`, `slug`, `name`, `level` (`reader`, `writer`, `owner`), `uploads` (whether uploads are accepted; an external library accepts none, whatever the level), `dated`, `undated`, `trashed` |
| `GET /api/v1/libraries/{slug}/timeline?undated=&after=&limit=` | read | New: `items`, `more` and `next`; dated and undated assets are separate timelines |
| `GET /api/v1/libraries/{slug}/months` | read | New (feature `months`): `{"months": [{"month": "YYYY-MM", "count": n}, …]}`, newest first; the month of the wall-clock capture time; dated assets not in the trash; the counts add up to `dated` |
| `GET /api/v1/libraries/{slug}/months/{month}?after=&limit=` | read | New: one month, the shape of a timeline page, ordered by the wall clock; `limit` defaults to 200; something that is not `YYYY-MM` (01 to 12), or a cursor not of that month, is 400; a month with nothing is an empty page |
| `GET /api/v1/libraries/{slug}/trash?after=&limit=` | read | New: the same shape plus `trashed_at` and `kept_until` (§33) |
| `POST /api/v1/libraries/{slug}/ops` | write | Submit operations |
| `POST /api/v1/libraries/{slug}/batch` | write | New (feature `collections`): one list operation (`tag.add`, `tag.remove`, `favorite.set`, `album.add`, `album.remove`, `asset.trash`, `asset.restore`) on up to 1,000 assets, the body as `/ops`. Assets the library no longer has are left out and named instead of refusing the whole operation: `{"op_id", "seq"?, "duplicate", "left_out": [ids]}`; no `seq` when nothing was left to record; the same `op_id` again records nothing (`duplicate: true`, `left_out` worked out again). Anything else is 400 (`Instance::submit_batch`, `fotela-core/src/ops.rs`). `/ops` still refuses an operation naming a missing asset |
| `GET /api/v1/libraries/{slug}/assets?<filter>&after=&limit=` | read | New (feature `collections`): a page of one collection, the shape of a timeline page. The filter is exactly one of `album=<id>`, `tag=<name>` (matched as the journal folds it: trimmed, lower case), `favorite=1`, `undated=1`; none, two, or `favorite`/`undated` other than `1` is 400; an album the library does not have is 404; a tag nobody carries is an empty page. Order: the dated by wall-clock capture time, newest first, then the undated by `sort_ts`, newest first; the cursor is `d.<captured_local>.<id>` or `u.<sort_ts>.<id>`, so a page may end among the dated and the next begin among the undated. Not in the trash. `limit` defaults to 200 |
| `GET /api/v1/libraries/{slug}/assets/ids?<filter>` | read | New: `{"ids": […]}`, every id of the collection in the same order (the page's select-all); the same 400 and 404 |
| `GET /api/v1/libraries/{slug}/albums` | read | New: `{"albums": [{"album_id", "title", "count", "cover"?}]}` by title (case folded); `count` is of assets not in the trash; `cover` is the album's first item in collection order, absent for an empty album. Since `share-albums` each album also says `shared` (whether showing it outside the library is on), `people` (`[{"account_id", "name"}]`, the accounts named on it, kept while sharing is off; the id stands for the name when no account has it) and, once a record has changed it, `changed: {"by", "at"}` (`by` is the account's name for an actor `user:<account_id>`, or the actor as written, such as `web`) |
| `GET /api/v1/shared` | session | New: `{"albums": […]}`, the albums of any library that are shown to the one who asks, each with `album_id`, `title`, `count` and `cover?`, by title. Empty for an administrator, and when there are no accounts. It carries no `shared`, `people` or `changed`: those are the members' business |
| `GET /api/v1/albums/{album_id}` | read or shown | New: one album of any library, the object of the albums route below; 404 for an album that does not exist, or that is not shown to the one who asks and the library has no grant for. A member of the library gets `shared`, `people` and `changed` too; an account it is shown to does not, and the cover's `favorite` is false |
| `GET /api/v1/albums/{album_id}/assets?after=&limit=` | read or shown | New: a page of one album, the shape and order of `…/assets?album=`; `limit` defaults to 200; for an account it is shown to every item has `favorite: false` |
| `GET /api/v1/albums/{album_id}/archive` | read or shown | New (`archive.rs`): the album taken whole, a ZIP of every file of its assets not in the trash (a Live Photo's still and video both), in the album's order. Stored entries, streamed as it is written (`Transfer-Encoding: chunked`, no length), ZIP64 for a file of 4 GiB or more; nothing is written on disk. Entry names are the imported names made plain (no folder separator, no leading dot), a second of the same name, case aside, becoming `name (2).ext`; each entry's time is the local capture time. `Content-Disposition: attachment` with the album's title and `.zip`; `no-store`. A file that cannot be read any more is left out; a read error in the middle ends the body with an error, so a broken download never looks whole |
| `GET /api/v1/people` | session | New: `{"people": [{"account_id", "name"}, …]}`, every enabled account but the one who asks, by name, for choosing who to show an album to. Names only: no login, role or grant |
| `GET /api/v1/libraries/{slug}/tags` | read | New: `{"tags": [{"name", "count"}]}`, the tags some asset not in the trash carries, by folded name |
| `GET /api/v1/assets/{asset_id}` | read or shown | New: the asset of §31.4; absent is 404. Through an album grant (an account with no grant on the library) it is answered only for an asset in an album shown to that account and not in the trash, with `albums` naming only the shown albums, `tags` empty and `favorite` false; anything else is 404 |
| `GET /api/v1/libraries/{slug}/changes?after=&limit=` | read | New: the page of §31.4; `limit` defaults to 200. A position that no longer fits is 410, with `start_over: true` in the body; something that is not a position is 400; a library the person has no access to is 404 whatever position is given |

The answers that are read have shapes of their own (decided by the user on 2026-11-30: there was no compatibility to keep; OpenSpec D13). Only what could not be fixed later by adding fields was changed: **every answer is an object; what is not known is absent and never written as `null`; paging is always `more` (whether there is more now) and `next` (passed back as `after`)**. The routes that change things have no second address, so who may do what is decided once, in the route table. More fields in timeline entries can be added later. Since 2026-12-02 every error answer is `{"error", "code"}`: the code is the status's own unless one status covers cases a client must tell apart (`code` in `serve.rs`, the list in [the app contract](../reference/app-contract.md)); codes are only added, and a client treats one it does not know as its status's. One was added on 2026-12-01: `aspect`, the width ÷ height an item is shown at once upright (rounded to 4 places; absent when the size is not known), on timeline, month and trash items and on the asset (§31.4) and so in the changes feed. It is worked out by `fotela_media::shown_aspect` beside `thumbnail()`: a video is turned by `exif.rotation`, everything else by the EXIF orientation, as its thumbnail is. Another on 2026-12-02 (OpenSpec `share-albums`): the four routes for albums shown outside their library, `shared`, `people` and `changed` on the albums of a library, and `album.share`, `album.grant` and `album.revoke` among the operations `/ops` takes; `favorite` is `false` (never a favourite of the library's members) on the covers and items an account is answered through an album grant. Another on 2026-12-02 (OpenSpec `web-organise`): `favorite: true` on timeline, month, trash and collection items of a favourite, absent otherwise; and the batch route above, the reads of albums, tags and collections, and the feature `collections`.

The only routes that can change something without a token and without `Origin` are the device login (`POST /api/v1/devices`) and the upload preflight.

**The promise**: these routes, the upload routes (§30), and `/t/` and `/o/` which stay where they are. It starts from the first phone app release, or the first deployment of a page that does not ship with the server, whichever is earlier; before that the shapes may still change. Within one version only routes, fields, parameters and kinds of change are added, and the meaning of what exists is not changed; a client ignores fields and kinds it does not know. The server answers the current version and the one before. The older unversioned addresses that repeated what is here (`/api/session`, `/api/libraries`, `/api/timeline`, `/api/libraries/<slug>/ops`, `/api/devices`) no longer exist and answer 404 (§32). Managing accounts, creating the first administrator, watched folders, time zones and backup are not in the promise.

`version_1_answers_have_exactly_these_fields` in `crates/fotela/tests/app_interface.rs` pins every answer field by field: removing, renaming or retyping one fails it.

### 31.6 Not done, not verified

- **No phone app has used it.** The first real client is the page of §32: session, devices, libraries, timeline, asset and trash use the routes here; nobody uses `changes` yet.
- Search is not built. Lens and exposure are not recorded; the extractor and the sidecar would have to change first.
- Measured 2026-11-30 on 20,000 synthetic photos: a page of 500 items takes 16 milliseconds, and reading it all from the start 0.7 seconds (release, this machine). 100,000 photos were not measured (`p1-scale-acceptance`).
- On Linux and Windows it runs only in CI (all jobs passed when it was added).

`GET /api/v1/assets/{asset_id}/jpeg` answers a full-size upright JPEG copy of a HEIC or DNG photo, made when asked and never stored (not under `derived/` either): 200, `Content-Type: image/jpeg`, `Cache-Control: no-store`, `Content-Disposition: attachment` with the original's imported name with its extension replaced by `.jpg` (`<asset_id>.jpg` when there is no name). 404 `no copy` when there is no such asset, it is in the trash, its type has no copy (`copy` is absent), the original is lost, or it does not decode. It needs what `/o/{asset_id}` needs (`Shown(Asset)`).

# Design

## Context

Routes are entries in `serve.rs` `table()`; `what_each_route_needs_is_exactly_this` pins what each needs. The index changes in two functions, `put_sidecar` (facts from files: import, upload, watched folders, scan, reextract, adopt, interrupted-import recovery) and `apply_record` (decisions). A merge changes sidecars and rebuilds the index. A purge deletes the asset's rows. The viewer reads on its own read-only connection while one writer thread writes, so a read transaction sees one committed state.

What the first version of this design got wrong: it made the feed positions in the journal. An import writes no journal record, so uploads, watched folders and scans would never have appeared.

## Goals / Non-Goals

**Goals:**

- A client released today works against later servers, or is told exactly which side to upgrade.
- Catching up costs what changed, not the whole library, and survives a server restart.
- A client that applies the feed has the same view as one that reads everything.

**Non-Goals:** the apps, the new page, uploads, push, more write operations.

## Decisions

**D1. What is promised.** The version 1 routes of the table below, the upload routes, and `/t/{asset_id}/{edge}` and `/o/{asset_id}` where they are. Media addresses are not moved under `/api/v1`: they are already content-versioned or revalidated, and a second address would split browser caches. Administration, setup, watch and time zones are left out because no app needs them; they can be added later. *Alternative:* version everything now; rejected, it freezes shapes the front-end design has not seen.

| Route | Needs | Answered by |
|---|---|---|
| `GET /api/v1` | nothing | new |
| `GET /api/v1/session` | nothing | new (D13) |
| `POST /api/v1/session` | nothing | as `/api/session` |
| `DELETE /api/v1/session` | a session | as `/api/session` |
| `POST /api/v1/devices` | nothing (page or device) | as `/api/devices` |
| `GET /api/v1/devices` | a session | new (D13) |
| `DELETE /api/v1/devices/{device_id}` | a session | as `/api/devices` |
| `GET /api/v1/libraries` | a session | new (D13) |
| `GET /api/v1/libraries/{slug}/timeline` | reader | new (D13), the same items as `/api/timeline` |
| `POST /api/v1/libraries/{slug}/ops` | writer | as `/api/libraries/{slug}/ops` |
| `GET /api/v1/assets/{asset_id}` | reader | new |
| `GET /api/v1/libraries/{slug}/changes` | reader | new |

**D2. The promise starts** with the first phone app release or the first deployment of a page that does not ship with the server, whichever is first. Until then a shape may still be corrected, with the pinning test changed in the same commit.

**D3. One version number for the whole interface, in the path.** Within a version, fields, routes, feed entry kinds and accepted parameters are only added; a client ignores fields and entry kinds it does not know. A server answers its current version and the one before it.

**D4. Old addresses stay as they are** until a new page replaces the present one; they are the page's own and no promise covers them. Changes (login, logout, device login and revoking, operations) have one handler at both addresses, so the rules about who may do what cannot drift. What is read may differ in shape (D13).

**D5. The feed carries state, not operations.** An entry says "this asset (or album) now looks like this" or "is gone". An old client cannot interpret an operation invented after it; it can always take a state. Repeating an entry is harmless. *Alternative:* journal records; rejected for that reason and because imports have none.

**D6. A counter per library, stamped inside `put_sidecar` and `apply_record`.** Tables, outside the canonical dump like `external_seen` because a rebuild stamps in another order than live writes did:

- `feed_head(library_id, rev)`: the library's last stamp.
- `feed_change(library_id, kind, id, rev)`, primary key `(library_id, kind, id)`, indexed on `(library_id, rev)`: the latest stamp of each asset and album, kept when the thing is gone.
- `feed_open(library_id, open_id, first_rev)`: one row per library per writable open.

Per library, so that a position says nothing about activity in libraries the reader was not granted. Stamping is in the same transaction as the rows, and there is one writer, so commit order is stamp order. Explicit calls, not SQL triggers: what stamps is visible where the rows change, and a delete has to stamp an album's members before the cascade removes them. *What stamps:* `put_sidecar` its asset (nothing when the sidecar is refused as a duplicate asset id), and for a stub the absorbed id; each operation the assets it touches; album operations the album, plus the assets added, removed, or in a deleted album, because an asset's entry lists its albums.

**D7. A position is `<open_id>.<rev>.<view>`, opaque to clients.** The index epoch cannot serve: it changes at every open. At every writable open, after the index is opened or rebuilt and before the journal is replayed, each library gets a `feed_open` row with a fresh random ULID of its own (not from `Env.ids`; shared, a position of one library would be taken for one of another) and `first_rev` = the last stamp + 1. A position is continuable when its `open_id` is known and its `rev` is at most the last stamp that open reached (the next open's `first_rev` − 1, or the current stamp for the newest). So:

- a restart keeps positions valid;
- a rebuild makes a new file with none of the old ids, so every old position is refused;
- an index put back from an older copy does not know the opens made since, and stamps lost with an uncommitted transaction are beyond the range; both are refused instead of silently reusing numbers.

`library create` writes the row for a library made while the instance is open. *Alternative:* one random id per index file; rejected, it misses the last case.

**D8. `view` in the position** is a short hash of `THUMB_VERSION` and which decoders work (HEIC, RAW, video), computed once when `serve` starts. An asset's `thumb` and `version` depend on these and nothing stamps when they change; a position with another `view` is refused. Kept in the position rather than the index because only `serve` probes decoders.

**D9. One read transaction per answer.** Stamps, rows and the returned position come from one snapshot. Entries are ordered by stamp; a thing that changes while a client pages moves to a later stamp, so it may be sent twice and is never missed. Without `after`, the answer starts at stamp 0 and skips what is gone: the whole library and the changes after it are one sequence with no gap. Every answer has `changes`, `next` (the position to continue from) and `more`. At most `MAX_PAGE` (500) entries.

**D10. A position that cannot be continued is `410`** with a JSON body saying `start_over`. The client reads from the start and drops what did not appear. A malformed position is `400`. Grants are decided first: a library that is not granted is `404` whatever the position.

**D11. An asset entry is the asset detail**, one shape in both routes, trashed assets included and marked: every field of a timeline item with the same name and meaning (`id`, `captured` as text, `mime`, `duration_ms`, `name`, `live_video`, `thumb`, `version`), and `captured_offset_min`, `sort_ts`, `imported_at`, `width`, `height`, `orientation`, `gps`, `camera_make`, `camera_model`, `title`, `description`, `favorite`, `trashed_at`, `tags`, `albums` (ids), `files` (`role`, `mime`, `size`, `content_hash`, `name`). One version must not give one name two shapes. Absent rather than null when unknown. Never a locator or a sidecar key. An asset without a primary blob (its content belongs to another asset) is not listed and answers 404, as in the timeline. The id of a merged asset answers with the asset it was merged into; a stale id in the feed is "gone". An album entry is `id` and `title`. `/t/` and `/o/` keep refusing trashed assets.

**D12. `GET /api/v1`** answers `{versions, limits: {changes, timeline}, features}`. It names no software version, library or account: it is readable before logging in.

**D13. Version 1 answers are shaped for clients, not for the present page** (user, 2026-11-30: no compatibility to keep, make it the best shape). Changed is what could not be fixed later by adding:

- Every answer is an object: `GET /api/v1/libraries` is `{"libraries": [...]}`, so that it can gain fields.
- Absent, never `null`: `account` of `GET /api/v1/session` when nobody is logged in, `last_used` of a device.
- One way of paging: `more` says whether to ask again now, `next` is what to pass back as `after`. The timeline has no `next` on its last page; the feed always has one.
- A library says what the one who asks may do with it: `level` (`reader`, `writer`, `owner`) and `uploads`, true when an upload would be taken, which an external library refuses whatever the level is. `library_id` is there because a slug may change one day and a cached library must be found by something that does not.

Left for later because they can be added: error codes beside the `error` text, operations in bulk, more fields in a timeline item.

## Risks / Trade-offs

- **[Stamping makes a rebuild slower]** → Measured with the `bench` example before and after: 100,000 assets with 100,000 records and with 1,000,000 records. The limit stays one minute (design.md 8.2). Measured 2026-11-30, once each: 17.22 → 19.61 s with 100,000 records, 29.30 → 38.90 s with 1,000,000. Within the limit, so stamping stays per change. A cheaper way exists if needed: no position can point into an index being rebuilt, so a bulk build may stamp everything once at its end. If that is not enough, come back to the user; do not move the limit.
- **[A crash during an import re-reads every sidecar, so it stamps the whole library]** → Accepted: clients read that library once more, and nothing is lost or wrong.
- **[A merge or a decoder change makes every client start over]** → Accepted: both are rare and done by hand.
- **[Gone entries and open rows are kept until a rebuild]** → One small row each. Every writing command opens exclusively, not only `serve`, so `feed_open` gains a row per library per command; rows whose `first_rev` equals the next one's cover no stamps of their own but their ids are still needed.
- **[A promise made too early freezes a shape]** → D2 leaves the shapes correctable until a client that cannot be updated with the server exists.
- **[`feed_*` left out of the dump hides a stamping mistake from `equivalence`]** → A property test follows the feed next to random operations and compares the result with a full read.

## Security review (2026-11-30, task 3.4)

Read: every new table entry, both handlers, the position parser, the tests that walk every route.

- **The device login's second address** has the same handler, JSON check and throttle: `the_version_1_device_login_takes_only_json`, `a_foreign_page_cannot_use_the_version_1_addresses`, `guesses_at_one_address_slow_the_other` (added by this review). The unit test in `serve.rs` lists the three routes a device may call without a token.
- **`GET /api/v1` without a session** names versions, limits and features only; `what_is_supported_is_said_without_logging_in` checks it names no library, login or software version. It answers the `Host` check and a bad `Bearer` like every other route (the 401 walk covers all 42).
- **404 against 410.** The guard decides before the handler; `a_member_without_a_grant_gets_404_whatever_the_position` compares whole answers with those for a library that does not exist.
- **What a position tells.** Stamps count changes of that library only (D6), open ids are random, and `view` says which decoders the server has, which `thumb` says already. A position of one library is refused in another.
- **What a reader sees.** Trashed assets and their details (agreed, D11's entry 5); `/o/` and `/t/` still refuse them. No locator, sidecar key or actor is answered (`no_answer_names_a_locator`).
- **Cost of a request.** A full page of 500 from a library of 20,000 takes 16 ms (release, this Mac) and 0.3 MB, all of it while holding the viewer's one index connection; the page size is clamped.

No finding is open.

## Migration Plan

The first writable open after the upgrade rebuilds the index (`SCHEMA_VERSION` 5). Going back to the older program rebuilds again. Truth files are not touched by either.

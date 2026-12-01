# Proposal

> Written 2026-11-28, rewritten 2026-11-30 after the premise was checked against the code and the open questions were settled with the user (design.md, D1 to D12). Server side only: the front end waits for a design of its own. No code is written until the task list is approved.

## Why

The page and the server ship in one binary, so routes change freely today. A phone app, or a page served from somewhere else, can be months older or newer than the server it talks to, so the routes such clients use need a version and a compatibility rule before the first one ships. A client that was offline also needs to ask what changed; nothing answers that, and the journal alone cannot: an import writes a sidecar and no journal record.

## What Changes

- `GET /api/v1`, without a session: which interface versions the server supports, its page limits and its features.
- Version 1 routes for session, devices, libraries, timeline and operations. Changes are answered by the handlers the unversioned routes use; what is read has shapes of its own (design.md D13). The upload routes are under `/api/v1` already.
- `GET /api/v1/assets/{asset_id}`: everything the index holds about one asset.
- `GET /api/v1/libraries/{slug}/changes`: the assets and albums that changed after a position, as they are now, and the ones that are gone. Without a position it lists the whole library.
- A compatibility promise covering the routes above, the upload routes, and `/t/` and `/o/` at their present addresses. It starts with the first phone app release or the first deployment of a page outside the server, whichever is first; until then version 1 may still change.

Nothing is removed. The unversioned routes and the present page stay as they are until a new page replaces them.

Out of scope:

- Any change to the page, and the choice of framework and deployment.
- Account administration, setup, watched folders and time zones under version 1.
- Read routes for albums, tags, favourites, trash and search (`web-organise`, `trash-and-gc`).
- Lens, exposure and other metadata the extractor does not record: a new sidecar field and extractor version is its own decision.
- Uploads (`upload-api`, done), push notifications, purging through a route.

design.md section 11 (the frozen on-disk format): not touched. The feed's tables are in the index; `SCHEMA_VERSION` goes from 4 to 5. `serve` writes nothing new: the tables change inside the index transactions that already exist.

Rows still change only through `put_sidecar` and `apply_record`; the stamping is inside those two. Every new route is an entry in `serve.rs` `table()` and is decided by `auth::decide`. A standing rule changes, with the user's yes (2026-11-30): the device login, the only change accepted with neither an `Origin` nor a token, gains a second address, `POST /api/v1/devices`, with the same handler, throttle and JSON-body defence. `CLAUDE.md` says so.

## Capabilities

### New Capabilities

- `app-interface`: the routes a client that is not shipped with the server may rely on, and how it learns what changed.

### Modified Capabilities

- `accounts`: the list of routes that answer without a session gains `GET /api/v1`, the version 1 session and device login routes, and names the two that exist already (`POST /api/devices` and the upload preflight).

## Impact

- `crates/fotela-index`: `schema.sql` (feed tables, `SCHEMA_VERSION` 5), stamping in `put_sidecar` and `apply_record`, feed and asset detail queries.
- `crates/fotela-core`: opening a feed at each writable open (`instance.rs`), `Viewer::changes` and `Viewer::asset`.
- `crates/fotela/src/serve.rs` and a new module for the version 1 handlers; `table()`.
- `crates/fotela/tests/accounts.rs` (`what_each_route_needs_is_exactly_this`), a new `crates/fotela/tests/app_interface.rs`.
- Existing data directories: the index is rebuilt once at the first open; `external_seen` and `watch_seen` start empty, so the next scan of an external library hashes every file again.
- No new dependency, no change to `deny.toml`.

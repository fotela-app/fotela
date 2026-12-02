# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes; revised 2026-11-30 after the front end was designed with the user (plan D20) and `app-interface` was merged. The user approved the design the same day. It waits for `web-app-foundation`; `/team-build web-virtualized-timeline` then starts by checking the premise against the code.

## Why

The page loads 240 items at a time and keeps every tile in the document; at 100,000 assets it has never been tried (HANDOFF), and plan P2 asks for a virtualised timeline at 60 fps on iPhone Safari. Picture sizes are in the index (extractor 2, design 21), but no timeline answer carries them, and the grid is square crops.

## What Changes

- The timeline of the new front end (plan D20: a static SPA built with Vite, React, TanStack Router, Query and Virtual), in the look and layout the user chose on 2026-11-30: today's warm neutrals, green accent and system fonts; a top bar, a sidebar, photos grouped by day, a date scrubber at the right; light and dark. The drawings are on the design canvas (https://claude.ai/artifact/2TXHR5cxxXioazoJGh8Yid, page "2. Screens"; private to the user). They are the reference for looks; this change is the reference for behaviour.
- Justified rows on desktop and phone, from each picture's displayed proportions; short days share a row on wide screens. A picture whose size is not known is laid out as a square.
- Only the rows near the viewport are in the document.
- The scrubber reaches any month without loading what lies between.
- Opening a photo and coming back returns to the same place. The viewer has no filmstrip.
- `/api/v1` gains, by addition only: the months of a library with their counts, a month's items, and what the layout needs of each item. The unversioned routes are not touched.
- English strings, through the catalogue of `web-app-foundation`.
- The rotation of a video is read at import (extractor 4, a new sidecar field `exif.rotation`, added by `reextract`), so a phone video filmed upright has a tall tile (the user, 2026-12-01).

Out of scope:

- Setting the new front end up at all: the source tree, the build, how its output reaches the binary, CI, licences, and carrying over what the present page does (login, account setup, devices, accounts, time zones, undated photos, video, Live Photos). That is `web-app-foundation`, which comes first.
- Selecting and changing things, albums, tags, favourites, archive (`web-organise`). Trash (`trash-and-gc`).
- Search, including the search dropdown of the drawings (no change covers it yet).
- Uploading from the page.
- Server-side rendering, TanStack Start, a Node server at run time (plan D20).
- Deploying to Cloudflare: deferred (the user, 2026-11-30).

design.md section 11 (the frozen on-disk format): no existing field changes meaning; the sidecar gains the field `exif.rotation` the way extractor 3 added `content_identifier`, last in `exif`, so older sidecars keep their bytes. The index may gain an index or column, which is a `SCHEMA_VERSION` bump and a rebuild.

Standing rules it comes near:

- Every new route is an entry in `serve.rs` `table()` and a line in `what_each_route_needs_is_exactly_this`; nothing decides access outside `auth::decide`.
- `serve` writes nothing new.
- No inline script or style, nothing fetched from another origin (no web fonts).

## Capabilities

### New Capabilities

- `timeline-page`: how the page shows a whole library as one scrollable timeline.

### Modified Capabilities

- `app-interface`: additions to what a client reads (months, a month's items, the shown proportions of an item).

## Impact

- The front-end source tree made by the change this depends on: the timeline, the scrubber, coming back from the viewer.
- `fotela-protocol` (the new field and its golden test), `fotela-media` (reading the rotation; the shown proportions), `fotela-core/src/reextract.rs`.
- `fotela-index/src/query.rs` (and perhaps `schema.sql`), `fotela-core/src/view.rs`, `crates/fotela/src/interface.rs`, `serve.rs` `table()`.
- `crates/fotela/tests/app_interface.rs` (`version_1_answers_have_exactly_these_fields`), `accounts.rs` (routes), API tests; a headless-browser walk on a synthetic large library.

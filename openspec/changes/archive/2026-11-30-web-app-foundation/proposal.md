# Proposal

> Written 2026-11-30 with the user's agreement that the front end gets a foundation of its own before `web-virtualized-timeline`. The user approved the design the same day; briefs are written by `/team-build web-app-foundation`, which starts by checking the premise against the code.

## Why

Plan D20 (decided 2026-11-30): the page becomes a static SPA built with Vite, React, TanStack Router, Query and Virtual. Today it is three hand-written files with no build step. Everything the plan still wants of the page (`web-virtualized-timeline`, `web-organise`, `web-review-queue`, `pwa-upload`) is built on the new one, and the new one can take its place only once it does all the old one does. Mixing that with the virtualised timeline would make one change nobody can review.

## What Changes

- A front-end source tree, `web/`, in this repository.
- Its build output, not committed, embedded in the binary. Without it the Rust build still works and embeds a page that says the front end was not built.
- CI builds and checks the front end once, and the three test legs use that output.
- The licences of the npm packages are checked in CI.
- The new page does what the present one does, in the look and layout the user chose (design canvas, page "2. Screens"): log in and out, set up accounts, change the password, devices, accounts, time zones, the dated and undated timelines, pictures, video, Live Photos, the original. At the end the three old files are deleted.
- The shell every later change needs: the top bar, the sidebar (a rail of icons between about 600 and 1100 px, tabs on a phone), light and dark, loading, empty and unreachable states, and one catalogue of strings (English; made so that a language is easy to add).

Out of scope:

- The virtualised, justified timeline (`web-virtualized-timeline`): here the timeline loads page after page, as now.
- Anything the present page cannot do: selecting, albums, tags, favourites, archive, trash, search, uploading. Their controls are not shown until they work.
- Any language but English, and choosing one.
- New server routes other than those that serve the page. (Removing the unversioned addresses that have a version 1 address was added at the end: the user, 2026-11-30.)
- Server-side rendering, TanStack Start, a Node server at run time (plan D20). Deploying to Cloudflare: deferred (the user, 2026-11-30).

design.md section 11 (the frozen on-disk format): not touched.

Standing rules it comes near:

- "Users install nothing": Node is needed to build fotela, never to run it.
- Every route in `serve.rs` `table()`: the page's addresses become entries; `what_each_route_needs_is_exactly_this` changes with them.
- A new licence is the user's decision: see what the user decided in `design.md`.
- `serve` writes nothing new.

## Capabilities

### New Capabilities

- `web-app`: how the page is built, embedded and addressed, and what it must keep doing.

### Modified Capabilities

- `accounts`, `app-interface`: the unversioned addresses that have a version 1 address are gone (session, libraries, timeline, operations, devices).

`viewer-page`, `accounts` and `time-zone` already say what the page does. What they say of the page is not changed; it is what the new page is checked against.

## Impact

- `web/` (new), `.gitignore`, `.github/workflows/ci.yml`.
- `crates/fotela/build.rs` (new), `serve.rs` (the page's routes), `crates/fotela/src/web/` (deleted at the end).
- `crates/fotela/tests/page.rs` (rewritten: it searches the text of the three files), `serve.rs`, `live.rs` and `accounts.rs` where they read them.
- `release-packaging`: the archive must be built with the front end; the notices of what is in the bundle.

# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Nothing here is approved for implementation: `/team-build pwa-upload` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

> Revised 2026-11-28 (plan v1.5, section 3.17): background backup is now the phone apps' job (plan P9), so this change shrinks to an installable page that uploads through the shared interface while it is open. Still nothing here is approved.

## Why

Plan P8 and 3.11: the page becomes installable, opens offline, and uploads from a phone with a queue that survives the screen locking. Criterion: 300 HEIC from an iPhone in one go, lock the screen mid-way, come back and it continues; removing the PWA does not affect what was uploaded. The plan is explicit about the limit: a web page cannot back up in the background on iOS, which is why the watch folder is the main path.

## What Changes

- A web app manifest and a service worker: installable, an offline shell (the app opens and says it is offline; cached thumbnails still show).
- Upload from the page through the upload interface of `upload-api` (the `upload` capability: one file per request, resumable by that interface's own protocol), with a queue in IndexedDB that continues when the page returns, de-duplicated by content hash computed in the browser.
- The page states plainly that uploads stop when the browser is closed, and recommends at most 500 files at a time.
- Touch gestures in the viewer (swipe, pinch) and a performance pass on phones.

Out of scope:

- Background backup: a platform limit of the web; the iOS and Android apps do it (plan P9, D4 as revised on 2026-11-28).
- Offline editing with later sync.

design.md section 11 (the frozen on-disk format): not touched.

Needs the user's decision before it is built (standing rules it comes near):

- The CSP must change to allow a service worker (`worker-src 'self'`) while still forbidding inline script and style.
- Plan says P8 can shrink to "installable plus resume" in a week if the watch folder works well: decide the size when it starts.

## Capabilities

### New Capabilities

- `mobile-upload`: sending photos from a phone's browser to the library, and using the page like an app.

## Impact

- `crates/fotela/src/web/`: manifest, service worker, upload queue, gestures.
- `serve.rs`: CSP, manifest and worker routes.
- Manual iPhone testing.

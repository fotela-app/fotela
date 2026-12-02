---
title: The server and the web slice
status: current
last_reviewed: 2026-12-01
applies_to: [crates/fotela/src/serve.rs, crates/fotela-core/src/view.rs, crates/fotela/tests/common/mod.rs]
---

# The server and the web slice

The page is a static SPA in `web/` (plan D20, design §32): Vite, React, TanStack Router and Query, Tailwind 4; no SSR, no Node at run time. Its output (`web/dist/page`, not committed) is embedded by `crates/fotela/build.rs` (`build/table.rs`); without it the binary holds a small page saying so. Its ten addresses (`web/src/paths.json`, held to the route table and to the router by tests) are entries that need nothing and answer the same document to everyone; `GET /assets/{file}` serves the embedded table only, `immutable`; there is no catch-all. In the page: `src/api/` (shapes as values, types derived; `walk/contract.ts` holds them to the real answers), `src/i18n/en/` (every string a person reads; a literal in a component fails the checks; text that is data carries `translate="no"`, a date or number standing alone is in `<time>` or `data-format`), `src/shell/`, `src/screens/`, `src/ui/`. Only fotela's tokens exist as colours and sizes (`src/theme.css`). What does not work yet is absent, not disabled. A failed re-read keeps what is shown (decide by `data`, not `isError`); a 401 resets every query and shows the login form. No new npm package and no new licence without the user.

`crates/fotela/src/serve.rs` is axum on 127.0.0.1 unless `--listen` names another address (design §28); it rejects requests whose `Host` is neither a loopback name nor the host of an `--origin`, and takes a browser's change only from one of those origins. Reachable from elsewhere (a non-loopback address, or any non-loopback `--origin`, which covers a proxy on the same machine) it refuses to start without an account or with `--no-login`. `serve` does not terminate TLS: a reverse proxy does, and that route was tried once with a real iPhone, through Tailscale serve (design §28.8). The CSP forbids inline script and style, and `data:`. Routes: `/api/v1/libraries`, `/api/v1/libraries/<slug>/timeline` (cursor is `(sort_ts, asset_id)`; dated and undated assets are separate timelines), `/t/<asset_id>/<256|1440>`, `/o/<asset_id>[?role=live_video]` (the original's bytes as stored, the primary file unless a role is named; the id of a merged asset answers with the asset it was merged into, here and on `/t/`; streamed in 256 KiB chunks on blocking threads, one byte range, `ETag` = content hash, `private, no-cache`; it takes no decoder permit). The policy allows `media-src 'self'`. The page plays a video from `/o/` and falls back to the still frame and a download link on the player's `error` event; pictures show the thumbnail, except a GIF, which is shown as its original (the thumbnail when that fails or motion is reduced). A timeline item with a video half says `live_video: true`, and the page then offers a button that plays `/o/<id>?role=live_video` in place. The test harness for the real server (`Server`, `Reply`, `item_named`) is in `crates/fotela/tests/common/mod.rs`; clips have no date, so they are on the undated timeline.

Thumbnails are made on first request and cached in `derived/` under a key of content hash + `THUMB_VERSION` + orientation; the same version string goes into the URL so it can be cached forever. What cannot be thumbnailed returns 404 with `no-store` and nothing is cached, so support added later needs no cleanup.

A thumbnail embeds the RGB ICC profile of its picture byte for byte; pixel values are never converted (`thumb.rs` carries "pixels plus optional profile" from decode to encode, `icc.rs` refuses grey, CMYK and unreadable profiles). A HEIC thumbnail made by a decoder whose output cannot carry a profile (the ffmpeg fallback) is *provisional*: it is shown, but not written to `derived/`, and is answered with `no-store` and no `ETag`.

## 16. The timeline, thumbnails and originals (the first slice of P1)

This section began as the first slice of P1, built on 2026-11-25: a read-only subset of the P1 rows in §10 that touches nothing in §11. Later changes made `serve` the writer (§22) and added accounts (§27), listening beyond this computer (§28), uploads (§30), the version 1 interface (§31) and the page (§32). What follows is the reading side as it is now.

**The layers**

| Layer | Content | Place |
|---|---|---|
| Storage layer | The interface `DerivedStore`: `put_derived` / `get_derived`, addressed by "library + kind + content hash of the original". The plaintext implementation puts files at `derived/<slug>/<kind>/<first two characters of the hash>/<hash>`, writes atomically and does not flush to disk | `fotela-store` |
| Media layer | `thumbnail`: decode, scale, turn upright by the EXIF orientation, output JPEG. Built in are JPEG, PNG, GIF and WebP (pure Rust decoders, all licences on the allow-list); HEIC (§17), DNG (§18) and video (§19) go through separate programs | `fotela-media/src/thumb.rs` |
| Index layer | Read-only queries: timeline paging, counts, getting the primary blob | `fotela-index/src/query.rs` |
| Core layer | `Viewer`: opens the index read-only and offers the library list, timeline paging, thumbnails and originals. `Viewer::open` takes the shared lock; `serve` uses `Viewer::beside`, which takes none (§22) | `fotela-core/src/view.rs` |
| Executable | `fotela serve`: axum, the embedded page of §32 | `fotela/src/serve.rs`, `web/` |

**Interface**

The library list and the timeline are `GET /api/v1/libraries` and `GET /api/v1/libraries/<slug>/timeline` (§31). This section owns two routes:

| Path | Description |
|---|---|
| `GET /t/<asset_id>/<256\|1440>?v=<version>` | A thumbnail. When the version in the address matches the content, it is marked as an immutable cache. With `?trash=1` it answers only an asset that is in the trash (§33) |
| `GET /o/<asset_id>[?role=live_video]` | The original, given as the bytes in the store, with support for a single byte range (see "Viewing originals and playing video" below) |

**How it works**

- **The cursor** is `(sort_ts, asset_id)`, and the order is `sort_ts` descending, `asset_id` ascending. Burst shots in the same second and undated files of the same import share many equal `sort_ts` values, so there must be a second key. The query goes straight through the `asset_timeline` index, and a test asserts that it makes no temporary sort.
- **Dated and undated assets are two timelines.** The `sort_ts` of an undated asset is its import time, and mixed in they would all pile up at "today".
- **Two thumbnail sizes**: 256 (the grid) and 1440 (viewing one picture), as in plan §3.3. They are made on demand and put in `derived/` after they are made. A picture smaller than the target size is not enlarged.
- **The thumbnail version** = the first 8 characters of the original's hash + `THUMB_VERSION` + the orientation recorded in the index. It appears both in the kind name in `derived/` (`thumb256-v3-o6`) and in the `v=` of the address. When the way of decoding or scaling changes, add one to `THUMB_VERSION`; when a later extractor upgrade reads a different orientation, the version changes too. In both cases the old files and the browser caches become invalid by themselves. `THUMB_VERSION` is 3 (`fotela-media/src/thumb.rs`): 2 added the original's colour profile (§17.8), 3 the DNG tone (§18.5).
- **The orientation is applied once**: for the built-in formats and DNG the decoder does not handle the EXIF orientation, and `thumbnail` turns the picture upright after scaling, by the orientation recorded in the sidecar. For HEIC and video the decoder's rotation is final (§17, §19).
- **What cannot be thumbnailed is not cached**: when the type is not supported or the file cannot be decoded, the answer is 404 with `no-store`, nothing is left in `derived/`, and the page draws a placeholder itself. So support added later (HEIC, DNG, video) needed no cache to be cleared.
- **A provisional thumbnail is not cached either**: when HEIC is decoded by a decoder that cannot carry a colour profile (ffmpeg on the fallback path), the picture is still returned, but it is not written to `derived/`, and the response is `no-store` with no `ETag` (§17.8).
- **Decode limit**: the number of requests decoding at the same time does not exceed the number of cores (at most 8); the decoder's memory limit is 1 GiB.
- **One writer**: `serve` opens with `Instance::open`, holds the exclusive lock, and reads through `Viewer::beside` (§22). `Viewer::open`, which takes the shared lock and refuses to open when the index is behind the truth files, is for callers that are not the writer.
- **Who it answers**: `serve` listens on `127.0.0.1` unless `--listen` names another address (§28). It answers only requests whose `Host` is a loopback name with its port or the host of an `--origin`, so that another web page cannot resolve its own domain to this computer to read the library. Every response carries a content security policy, and the page has no inline script or style.

**Not built**

- Transcoding: a video the browser cannot play is given as a still frame and a download link.
- Virtualising the grid: the page (§32) scrolls without end, 240 items at a time, and the DOM only grows and never shrinks. A few thousand pictures are fine; a hundred thousand wait for the OpenSpec change `web-virtualized-timeline` (§32.6).
- Pre-generating thumbnails: a thumbnail is made the first time it is seen. Measured on 2026-11-25: the 256 size of 659 real photos, made concurrently, took 2.6 seconds in all, so it is not needed for now.
- The grid uses square crops and does not depend on width and height (which the index has held since §21).

**Viewing originals and playing video** (OpenSpec change `serve-originals-and-video`)

- **`/o/<asset_id>`** gives the original bytes of the asset's primary file, or of the file of the role named by `?role=live_video`, read from the storage layer through `Viewer::original`; the handler gets no path or locator. The id of a merged asset answers with the asset it was merged into (§23). An id that is in the trash, does not exist or is malformed is always 404 with `no-store`, and so is an asset of an external library tagged `original missing` (§24). Like the other routes it goes through the `Host` check and the same security response headers.
- **Byte range**: only one range is accepted, in three forms, `bytes=a-b`, `bytes=a-` and `bytes=-n`; when the end is beyond the file it is cut to the end of the file; a start at or after the end of the file (and `bytes=-0`) is 416 with `Content-Range: bytes */<length>`; several ranges, other units and malformed ones are all ignored and the whole file is given (RFC 9110 allows this). The parsing is in `fotela/src/range.rs`; it is a pure function with a line-by-line table test.
- **Response headers**: `Content-Type` is the type decided from the content at import; `ETag` is the quoted content hash (a strong validator); `Cache-Control: private, no-cache` (the bytes never change, but the asset may be put in the trash, so it cannot be "cached forever"; it asks each time and is answered 304); `Accept-Ranges: bytes`; when `If-Range` differs from the current `ETag` the whole file is given; `Content-Disposition: inline`, with the file name from import (`filename*=UTF-8''…` percent-encoded, plus a `filename` in which each non-ASCII character is replaced with `_`). HEAD comes with axum's GET route.
- **Streaming**: each time 256 KiB is read on a blocking thread, so one request has only one chunk in memory at a time; when the client disconnects the stream is dropped and the file is closed. **It takes no decoder permit**: that semaphore limits decoding, and a paused video would hold a permit for minutes.
- **The content security policy** allows `media-src 'self'`.
- **The page** (§32): an opened video plays from `/o/<id>` with `preload="metadata"` and `playsinline`, and when a thumbnail exists the 1440 size is the still frame; it does not play automatically. When the browser fires the `error` event it is replaced by the still frame (a placeholder when there is none), one sentence "This browser cannot play this video." and a download link; it does not guess beforehand with `canPlayType`. When you move to another asset or close the viewer, the `error` listener is removed first, then it pauses, removes `src` and calls `load()`, so that the browser ends the download (`web/src/screens/viewer/video.ts`). The viewer offers the original for download, saved under the name from import. A photo shows the thumbnail and not the original, because the browser cannot show the original of HEIC and DNG, and downloading a JPEG of more than ten million pixels on every step is not what a viewer should do. A GIF is the exception: it is shown as its original, and as the thumbnail when that fails or motion is reduced.
- **Tried in browsers** (2026-11-25, with the page of that time; Chrome in headless mode on macOS, a synthetic library): an H.264 MOV, a VP9 WebM, an HEVC MP4 and an MP4 marked HLG all play and seek, and the answers of `/o/` are all 206; an H.263 3GP and two kinds of AVI (Motion JPEG, MPEG-4) cannot play, and the page shows the still frame, that sentence and the download link; the "Original" link of a photo saves under the import name; at phone width (390 pixels) nothing overflows; the console has no error produced by the page's code, only the 404 for the thumbnail of the HLG clip that the browser itself recorded (by design it gives no picture). A synthetic 81 MiB video was also used to look at the download amount: after opening it without pressing play, only 1 MiB (1.2%) was fetched within 3 seconds, and then Chrome itself cancelled the request; after moving to a photo during playback, that request was cancelled, not one more byte was received, and the page no longer has a `<video>`. Safari has been tried only on a phone (§32.5).
- **The acceptance library** (measured on 2026-11-25): `/o/` of all 918 assets is byte for byte the same as the file in `originals/` (8 098 416 322 bytes in all, 14 seconds); of the 13 videos, three pieces of 1 KiB each were taken at the start, the middle and the end, and all 39 pieces are the same as the file, with a correct `Content-Range`. While downloading the largest, a 166 MB video, the resident memory of the server process went from 19.4 MiB to a peak of 20.0 MiB. In a synthetic test downloading a 256 MiB original, memory rose by only 1.4 MiB; with 10 downloads hanging that did not read, 16 thumbnail requests all returned within 0.12 seconds. Afterwards `originals/` and `meta/` matched the listing from before, `index.db` and its WAL were byte for byte unchanged, and `verify --full` had zero errors and zero warnings.

**Dependencies** (what the P1 rows of §9 came to)

| Purpose | crate | Licence |
|---|---|---|
| HTTP | `axum` 0.8 (only `http1`, `json`, `matched-path`, `query`, `tokio` on), `tokio` (`rt-multi-thread`, `net`, `sync`, `signal`) | MIT |
| Decoding and scaling | `image` 0.25 (only `jpeg`, `png`, `gif`, `webp`, `pnm` on) | MIT OR Apache-2.0 |
| The streamed response body of an original | `futures-util` 0.3 (only `std` on) | MIT OR Apache-2.0 |

`matchit`, the routing library of `axum`, is "MIT AND BSD-3-Clause". BSD-3-Clause is not on the allow-list, and `deny.toml` makes an exception for this one crate only. Unlike the other exceptions there, its comment does not record that the user accepted it. `fast_image_resize` is not used: the scaling that comes with `image` is fast enough.

**Verification**

- Tests cover: paging within equal timestamps by the cursor, orientations 1/3/6/8, a transparent background, a bad file, regeneration after `derived/` is deleted, the truth files byte for byte unchanged before and after viewing, readers and writers excluding each other, `Viewer::open` refusing when the index is behind, an end-to-end test with a real process and a real socket, and the `Host` check. CI runs them on Linux, macOS and Windows.
- Real data (measured on 2026-11-25, the acceptance library of 918 files): each of the 918 assets is listed once; all 659 decodable files give a picture with no failure; for the 125 real photos with orientations 6 and 8, width and height are swapped at both sizes (this shows only that they were turned; whether the direction is right is guaranteed by the unit tests on synthetic pictures); the file listing, sizes and modification times of `originals/` and `meta/` are the same before and after, `index.db` is byte for byte unchanged, and `verify --full` has zero errors. The two sizes of thumbnails come to 211 MiB in all (the 1440 size takes most of it).
- The page of that time was walked through with headless Chrome on a synthetic library: grouping by month, placeholders, viewing one picture, keyboard paging, the undated page, phone width, and no errors in the console. The page now is §32; its checks are in §32.5.
- **Real photos have been looked at only by the user.** The acceptance library is private, and during development only counts, sizes and response headers were checked; no picture was taken out to look at. On 2026-11-30 the user looked through a clone of it on an iPhone (§28.8, §32.5) and reported four faults of the page, none about orientation or colour, and looked again after the fixes.
- In the real data one group falls in "January 1980": the camera clock of at least one file was reset, and it is now permanently placed under a 1980 path. This is exactly what "spot-check the dates before importing for real" guards against.

---

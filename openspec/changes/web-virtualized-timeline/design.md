# Design

## Context

Checked against the code on 2026-11-30:

- `GET /api/v1/libraries/{slug}/timeline` pages by an opaque cursor (`(sort_ts, asset_id)`, at most 500 items); dated and undated assets are separate timelines. The old `/api/timeline` gives the same items. Nothing gives counts by month.
- A timeline item has `id`, `captured`, `mime`, `duration_ms`, `name`, `live_video`, `thumb`, `version`: **no width, height or orientation**. Asset detail has them, one asset at a time.
- The stored width and height are not turned by the orientation (design 21). JPEG, PNG, GIF, WebP and DNG are turned by the EXIF orientation when shown; HEIC and video by their decoder. HEIC without EXIF sizes, and AVIF, have none. A DNG's size is the whole sensor, and its thumbnail is the default crop, so the two proportions differ a little.
- **`sort_ts` is not the wall clock.** It is the local time less the offset when one is known. Headings show the local date. So around a month's end, photos taken in different zones can come in an order in which the local months alternate. A month is therefore not one unbroken run of the cursor.
- The index on the timeline is `(library_id, trashed_at, sort_ts DESC, asset_id)`; none is on `captured_local`.
- The page is three files embedded with `include_str!`, each with its own line in the route table, under a policy with no inline script or style and images only from the server itself (so no `data:` images either).
- `GET /api/v1/libraries/{slug}/changes` (app-interface) says what changed after a position.

## Goals / Non-Goals

**Goals:**

- Plan P2's criterion: smooth at 100,000, 60 fps on iPhone Safari.
- Nothing a person is looking at moves, unless they move it.

**Non-Goals:**

- Those listed as out of scope in the proposal.

## Decided by the user (2026-11-30)

- The stack: a static SPA with Vite, React, TanStack Router, Query and Virtual (plan D20). This replaces "still three static files, no framework, no build step".
- The look and layout (proposal, first point), justified rows on desktop and phone, no filmstrip.
- English only for now; made so that a language is easy to add.
- Cloudflare is deferred: the page is served by `fotela serve` and nothing else for now.
- Between phone and desktop widths (about 600 to 1100 px) the sidebar is a rail of icons; drawn on the canvas.
- The page re-reads when it gets the focus back; following the changes feed while open can come later.

## Decisions

The user approved these on 2026-11-30. (A check against the drawings had found that 2 and 6 contradicted each other, since a month in `sort_ts` order would break a day into pieces where zones differ, so the order in 2 was changed; and that 7 to 9 were missing. The user approved those too.)

**1. The foundation comes first**: `web-app-foundation` sets up the tree, the build, embedding, CI and licences, and carries over what the present page does. (The user agreed on 2026-11-30 to a change of its own, to the same repository and to not committing the output; that design is there.)

**2. The months come first, and a month is asked for by name.** A route gives each month of the local date with its count; the timeline takes a month and gives that month's items, ordered by `(captured_local DESC, asset_id)`, paged within it, so that each day is one unbroken run under its heading. Because of the order described in the context, the present cursor cannot "jump to a month". This needs an index that starts with the library and `captured_local`, a `SCHEMA_VERSION` bump. The order differs from that of the present timeline only where zones differ.

**3. An item says what its picture looks like when shown.** Either `width`, `height` and `orientation` with the meaning they have in the asset detail, and the client turns them; or one field with the displayed proportions, worked out by the server. Decided (11 below): the server's, since which formats are turned by orientation and which by their decoder is the server's knowledge. Absent when not known. It decides the tile only; the picture covers the tile, so a DNG's small difference is a trim.

**4. The scroll height is an estimate until a month is loaded.** Justified rows depend on every picture's proportions, so counts cannot give an exact height (the first version of this design said they could). A month not loaded yet has a height estimated from its count. When one above the viewport turns out different, the scroll position is corrected by the difference in the same frame, so what is on screen does not move. Sending all proportions of 100,000 assets at the start was the alternative: several hundred kilobytes before the first picture, for a precision nobody sees.

**5. Rows are virtualised with TanStack Virtual; months are cached by TanStack Query; the place is in the URL through TanStack Router**, so back, reload and a shared link within the household come to the same place.

**6. Groups are by local day** inside a month, newest first, as the headings read. Two short days share a row on wide screens only. A heading names the weekday, day and month, and the year where it changes or the list begins; there is no heading for the month.

**7. The undated timeline looks the same and has no months.** Same tiles and justified rows, in the order it has now, page after page, virtualised; no day headings and no scrubber, because there are no dates.

**8. The scrubber shows years, and where the person is.** On wide screens a column of years at the right with a marker for the day in view; on a phone a tab at the right edge naming the month, shown while scrolling, that can be dragged. Dragging names the month under the finger and loads it on release.

**9. The viewer steps across months.** Next and previous follow the order of the timeline past the end of what is loaded, and read the neighbouring month ahead of need. Closing returns to the photo last shown.

## Where the drawings show more

The drawings are the whole of the first release. Of them this change makes the timeline (`Timeline`, `Tablet`, `PhoneTimeline`, light and dark), the stepping of the viewer, and the timeline's loading state. The shell, the viewer's details panel, login and accounts, and the empty and unreachable states come from `web-app-foundation`. The search field and its dropdown, Upload, Albums, Favourites, Tags, Archive, Trash and the selection bar belong to other changes and are absent until those are made, so until then the page has fewer controls than the drawings.

## Premise check (2026-12-01)

Checked against `main` at `204ba9a` before the briefs were written:

- `web-app-foundation` is merged and archived. The page is in `web/`; `@tanstack/react-virtual` is already a dependency but unused. The timeline (`web/src/screens/Timeline.tsx`) still groups by month in square cells, loads 240 items at a time with an `IntersectionObserver`, and keeps every tile in the document. `useKeepPlace` and the return from the viewer both find tiles with `querySelectorAll("[data-asset]")`, which a virtualised grid breaks.
- **The stored size turned by the orientation is what the thumbnail shows, for pictures**: on the acceptance library, 698 of 698 cached 256 px thumbnails of JPEG, HEIC and DNG have the proportions of the stored width and height, swapped for orientations 5 to 8, within 2% (DNG's crop included). HEIC is turned by its decoder, and on all 40 files its own turn agreed with the EXIF orientation.
- **For video it is not**: a video records the container's size and no orientation. The test clip `quarters-sideways.mov` is recorded 96 × 64 and shows 64 × 96; 1 of the 5 MOVs of the acceptance library comes out the wrong way. Hence decision 10.
- `captured_local` enters the index only through `LocalDateTime`, so its first seven characters are always a month.
- `examples/bench.rs synth` writes photos of one size, one zone: it cannot show a justified layout or a month's end. Hence decision 17.
- The trash answer flattens the timeline item, and `web/src/api/shapes.ts` refuses a field it does not know: the new item field, the page's shapes and the walk's `contract` must change together.

## Decided on 2026-12-01

**10. The rotation of a video is recorded** (the user chose to fix it in this change rather than to show videos square). Extractor 4 reads the rotation of the video track's display matrix (`tkhd`), and records `exif.rotation`: degrees clockwise, 90, 180 or 270, absent when 0 or not a quarter turn (a mirrored matrix counts as none). It is written last in `exif`, after `content_identifier`, so older sidecars keep their bytes; a new field does not raise `v`. `orientation` keeps its EXIF meaning and is not reused for video. `reextract` from extractor 3 or older may add `rotation` where there was none, and nothing else beyond what the earlier versions allow. Thumbnails do not use it (the video decoder already turns the frame), so no thumbnail `version` changes. The acceptance library is re-extracted on a clone; applying it to the library itself is the user's call.

**11. The proportion an item is shown at is `aspect`**: width ÷ height once upright, a number rounded to 4 decimal places, absent when the size is not known. One function beside `thumbnail()` in `fotela-media` decides it, so the two cannot drift: video swaps width and height for a rotation of 90 or 270; every other kind swaps them for an orientation of 5 to 8. It is on every timeline item, so also on month pages and in the trash; the asset detail keeps its stored `width`, `height`, `orientation` and does not gain it.

**12. Two routes, by addition.** `GET /api/v1/libraries/{slug}/months` answers `{"months":[{"month":"YYYY-MM","count":n}]}`, newest first, counting dated assets not in the trash. `GET /api/v1/libraries/{slug}/months/{month}?after=&limit=` answers a page of the shape of the timeline's, `{"items":[…],"more":bool,"next"?}`, in the order `(captured_local DESC, asset_id)`, at most 500 items; a month that is not `YYYY-MM` is 400, a month with nothing is an empty page. Both need `Reader(Slug)` and answer `no-store`. The timeline route does not change; the undated timeline keeps using it. The index gains `asset_local (library_id, trashed_at, captured_local DESC, asset_id)` and the column `rotation`: `SCHEMA_VERSION` 7. Cost: the index is rebuilt on first open, and the next `scan` of an external library reads every file once more (`external_seen` is emptied by a rebuild).

**13. The place is two search parameters of `/photos/{slug}`**: `month` and `asset`, the first tile in view. They are replaced (not pushed) once scrolling has stopped: Safari refuses more than 100 `replaceState` calls in 10 seconds. No new page address. The router's own scroll restoration is not used for the timeline; a reload, back, or a link loads that month and puts that asset at the top.

**14. Corrections wait for scrolling to stop when nothing on screen depends on them.** On iOS Safari, setting the scroll position during a fling stops the fling. A month that loads while wholly above the viewport keeps its estimated height until scrolling has stopped; then its height and the scroll position change together in one frame. A month that loads in or below the viewport is laid out at once, the first tile in view held still. Months are fetched a screen or two ahead, so ordinary scrolling does not meet an empty slot. The iPhone check (16) decides whether this is enough.

**15. A month is fetched whole**: all its pages in turn, as one cached entry. It is the unit of layout and of the estimate.

**16. The iPhone check is a gate.** After the scroll core is built, the user scrolls a synthetic 100,000-asset library on their iPhone through Tailscale as in §28.8. The scrubber, viewer, undated timeline, states and keyboard, and the walk wait on it.

**17. A synthetic library of its own**: `crates/fotela/examples/large_library.rs` writes any number of photos across twenty years in many proportions and orientations, in zones that put photos of one instant on both sides of a month's end, a share of them undated, and the test clips once each.

## Open Questions

None.

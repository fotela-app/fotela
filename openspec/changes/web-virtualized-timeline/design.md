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

**3. An item says what its picture looks like when shown.** Either `width`, `height` and `orientation` with the meaning they have in the asset detail, and the client turns them; or one field with the displayed proportions, worked out by the server. Proposed: the server's, since which formats are turned by orientation and which by their decoder is the server's knowledge. Absent when not known. It decides the tile only; the picture covers the tile, so a DNG's small difference is a trim.

**4. The scroll height is an estimate until a month is loaded.** Justified rows depend on every picture's proportions, so counts cannot give an exact height (the first version of this design said they could). A month not loaded yet has a height estimated from its count. When one above the viewport turns out different, the scroll position is corrected by the difference in the same frame, so what is on screen does not move. Sending all proportions of 100,000 assets at the start was the alternative: several hundred kilobytes before the first picture, for a precision nobody sees.

**5. Rows are virtualised with TanStack Virtual; months are cached by TanStack Query; the place is in the URL through TanStack Router**, so back, reload and a shared link within the household come to the same place.

**6. Groups are by local day** inside a month, newest first, as the headings read. Two short days share a row on wide screens only. A heading names the weekday, day and month, and the year where it changes or the list begins; there is no heading for the month.

**7. The undated timeline looks the same and has no months.** Same tiles and justified rows, in the order it has now, page after page, virtualised; no day headings and no scrubber, because there are no dates.

**8. The scrubber shows years, and where the person is.** On wide screens a column of years at the right with a marker for the day in view; on a phone a tab at the right edge naming the month, shown while scrolling, that can be dragged. Dragging names the month under the finger and loads it on release.

**9. The viewer steps across months.** Next and previous follow the order of the timeline past the end of what is loaded, and read the neighbouring month ahead of need. Closing returns to the photo last shown.

## Where the drawings show more

The drawings are the whole of the first release. Of them this change makes the timeline (`Timeline`, `Tablet`, `PhoneTimeline`, light and dark), the stepping of the viewer, and the timeline's loading state. The shell, the viewer's details panel, login and accounts, and the empty and unreachable states come from `web-app-foundation`. The search field and its dropdown, Upload, Albums, Favourites, Tags, Archive, Trash and the selection bar belong to other changes and are absent until those are made, so until then the page has fewer controls than the drawings.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- Nobody has tried Safari at all yet (HANDOFF); who tests on an iPhone?

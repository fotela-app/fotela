# Tasks

`web-app-foundation` is done. The number in brackets is the brief under `briefs/`; its tier is in the brief's header and on its card.

## 1. Server

- [x] 1.1 Video rotation: extractor 4 reads the display matrix into `exif.rotation`; golden bytes; `reextract` may add it; checked on a clone of the acceptance library [01, leader]
- [x] 1.2 Index: the column `rotation`, the index `asset_local`, `SCHEMA_VERSION` 7; the queries for months and for one month, with their tests [02, leader]
- [x] 1.3 An item's shown proportions for each kind of file (JPEG with every orientation, HEIC, DNG, video turned and not, none known), checked against the thumbnails `thumbnail()` actually makes [03]
- [x] 1.4 `aspect` on every item; the months and month routes; the route table and its test; the pinned version 1 answers; the page's shapes and the walk's contract [04]
- [x] 1.5 Photos of different zones at a month's end: each is in exactly one month, and the counts agree with the items [04]
- [x] 1.6 A synthetic library generator: proportions, orientations, zones across month ends, undated, the test clips [05]
- [x] 1.7 Times at 100,000 synthetic assets, release build [leader, phase 5]

## 2. Page

- [x] 2.1 Justified rows by day: the layout and the height estimate as pure functions with their own tests [06]
- [x] 2.2 Queries for the months and a whole month; what trash, restore and time-zone changes do to them [07]
- [x] 2.3 Virtualised months, estimated heights and the corrections of decision 14; day headings; the place in the URL; coming back from the viewer [08]
- [x] 2.4 Tried on the user's iPhone with a synthetic 100,000 before the rest is built [09, gate: the user]
- [x] 2.5 Scrubber: years and the marker on wide screens, the dragged month tab on a phone, a slider from the keyboard [10]
- [x] 2.6 The viewer steps across months and loads the neighbouring one ahead; a link to an asset whose month is not loaded [11]
- [x] 2.7 The undated timeline in justified rows, virtualised, without headings or scrubber [12]
- [x] 2.8 Loading, empty and unreachable states; light and dark; phone and in-between widths; the grid from the keyboard [13]
- [x] 2.9 Headless walk of the production build at 100,000 synthetic assets: bounded tiles, a jump fetches no month between, nothing on screen moves, coming back, reload, 375 px, keyboard, no console error and no policy violation [14]
- [x] 2.10 A manual iPhone Safari check by the user of the finished page [leader, phase 5]

## 3. Docs and checks

- [x] 3.1 Docs, in English by `docs/AUTHORING.md`: `on-disk-format.md`, `reextract.md`, `video.md`, `index.md`, `app-interface.md`, `web-page.md`, `serve.md` where routes are listed, `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [x] 3.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, the `equivalence` run, the front end's own checks, `openspec validate web-virtualized-timeline --strict` [leader]

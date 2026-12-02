---
title: The web page
status: current
last_reviewed: 2026-12-01
applies_to: [web/]
---

# The web page

## 32. The page: a static single-page application

OpenSpec change `web-app-foundation` (plan D20). The page is in `web/`, a static single-page application with Vite, React, TanStack Router and Query, and Tailwind 4 (it replaced three hand-written files in `crates/fotela/src/web/`), with the look and layout of the design the user chose. It shows the timeline (dated and undated), the viewer, the trash (with putting in and restoring), login, and settings (accounts, devices, time zones, password, backup). **What does not exist yet does not appear** (albums, changing tags or favourites, archive, search, upload; the viewer's details only show the tags and favourite flag an asset has), and there are no greyed-out buttons. The timeline groups by month, in square cells, loaded page by page: by day, justified, and virtualised is `web-virtualized-timeline`.

### 32.1 Build and embedding

- The source is in `web/`, the output in `web/dist/page`, not committed. A `.gitignore` is committed in `web/dist/`: cargo has to watch a directory that exists, and watching one that does not exist recompiles every time (tried).
- `crates/fotela/build.rs` (the logic is in `build/table.rs`) writes the output as a table of "name, type, `include_bytes!`", with no new dependency. It accepts only `index.html` and the files under `assets/`; any other file, or an extension it does not know, is a build error: what has no address is not embedded.
- **It builds without the output**: a small page is embedded that says the front end was not built and how to build it. A machine without Node can still run `cargo build` and `cargo test`. With `FOTELA_REQUIRE_WEB=1`, a missing output is a build error; releases and CI both set it. `FOTELA_WEB_DIST` points to another directory.
- **A page that is not there cannot pass as tested**: with `FOTELA_TEST_WEB=works`, `tests/page.rs` fails if the small page is the one embedded; without it, it prints NOT TESTED.
- Running fotela needs only the executable itself (in the walk-through it was copied alone into an empty directory with `PATH` cleared, and opened).

### 32.2 Addresses

- The page has ten addresses of its own: `/`, `/login`, `/more`, `/photos/{slug}`, `/photos/{slug}/{asset_id}`, `/no-date/{slug}`, `/no-date/{slug}/{asset_id}`, `/trash/{slug}`, `/trash/{slug}/{asset_id}`, `/settings/{section}`. Each is an entry in the route table that needs nothing and answers **the same document, with the same bytes**, whoever asks and whether or not the named library and photo exist; `no-cache`. The document has no name of a library, account or asset in it.
- `GET /assets/{file}` serves only from that table, with the content hash in the name, `immutable`; a name that is not there gets 404 `no-store`.
- There is no catch-all: any other path is still 404, `/api/…` above all. `web/src/paths.json` is these addresses, and both the router tests in the browser and the Rust tests check against it.
- **The content security policy did not change by one word**: no inline script or style, no `data:` (`assetsInlineLimit: 0`), no network fonts. React's `style` goes through the DOM, which the policy allows.

- **The duplicate old addresses were removed** (the user 2026-11-30): `/api/session`, `/api/libraries`, `/api/timeline`, `/api/libraries/{slug}/ops`, `/api/devices`, nine routes in all, and only those under `/api/v1` remain; the old ones answer 404. The old addresses written in §16, §22, §27 and §28 are to be read this way. No client that uses them was ever released. No route says in its query string which library it means, and the guard does not read it from there (`Where` keeps `Slug`, `Asset` and `Upload`).

### 32.3 In the page

- `web/src/api/`: `shapes.ts` is the shape of every answer, as values at run time, with the types inferred from it; `client.ts` sends the requests; `queries.ts` has all the queries and changes. Everything that can use `/api/v1` does; creating the first administrator, accounts, time zones, the password and backup have no version 1 address, and use the unversioned `/api/…` ones.
- **401** (except from the login itself): the session becomes "nobody", and the other queries are cleared. Clearing cannot be only deleting the cache: a component that is looking at it does not know, and would keep showing the previous person's photos. So a query that someone is looking at is reset, and only one nobody looks at is deleted. The same holds when the person in the session changes.
- When focus returns (`visibilitychange` and the window's `focus`) it rereads; **when a reread fails it keeps what was shown**, and the top of the page says it cannot connect. The timeline keeps its position by itself after a reread (Safari has no scroll anchoring); when it is at the very top it does not move, and new photos appear there.
- Network requests ignore the browser's "offline" (`networkMode: always`): a server at home does not need the internet.
- **Strings**: `web/src/i18n/en/`, one file per area; the keys and placeholders of `t()` are typed. A string written in a component fails the checks (`scripts/check-strings.mjs`, using Vite's parser, because TypeScript 7 has none that can be called). Plurals use `Intl.PluralRules`, dates and numbers use `Intl`, and the language of the catalogue is `en-GB`. The server's error sentences are English and are shown as they are, marked as data; the only things the page says itself are cannot connect, 429, wrong login, and 5xx. Adding a language means adding another catalogue and a way to choose it, and the screens need no change; neither exists yet.
- **The pseudo language** (`vite build --mode pseudo`, for the walk-through only, not in the executable): every string is at least 40% longer, accented and bracketed, and dates are in German.
- When a video is left, the listeners are removed first, then it is paused, `src` is removed and `load()` is called, as in §16.
- The viewer is dark whatever the theme, and uses the dark set of values inside `.viewer-dark`.
- **With no accounts**, on a wide screen the sidebar's "More" leads to the settings (time zone, accounts); with accounts, the round button at the top right does. This item was found only by looking at screenshots: the design always has an account.

### 32.4 Licences and supply chain

- The packages that go into the output follow the list in `deny.toml` (the script reads it directly); those used only at build time also allow MPL-2.0, ISC, BSD-3-Clause, BlueOak-1.0.0, BSD-2-Clause and 0BSD (the last two with the user's agreement 2026-11-30). `npm run licences` checks every entry in the lock file, and also that the version is pinned, comes from npm, and has a hash.
- The entries that go into the output were checked on 2026-11-30: of 19, 18 were MIT and 1 Unlicense (`isbot`); `npm run licences` checks the current set. Three build tools also have code of their own in the output (Tailwind's base styles, Vite's preload, Rolldown's module runtime, all MIT), and they are checked against the list for the output as well. The licence texts are collected into one file by `scripts/notices.mjs`, embedded in the executable, with a link in the page.
- `npm ci --ignore-scripts`: the install scripts of packages never run.
- ESLint and jsdom were not used: they bring CC-BY-4.0 and Python-2.0, and also hold TypeScript at 6. oxlint and happy-dom are used.

### 32.5 Verification

Measured on 2026-11-30, this machine, macOS arm64, unless stated otherwise.

- Tests of components and logic: vitest in a fake browser (`npm test`).
- **The walk-through** (`web/walk/`, Node runs TypeScript directly, playwright-core, the real executable, a real browser, a production build, a synthetic library made by `examples/sample_photos.rs`): all items passed. The scenarios are in `web/walk/scenarios/`: `accounts`, `app`, `backup`, `devices`, `language`, `layout`, `login`, `trash`, `viewer`, `zones`, and `contract` in `web/walk/contract.ts`. `contract`: every shape in `shapes.ts` against the real answers, with one field more or fewer not allowed. `viewer`, `login`, `accounts`, `zones`, `devices`, `app`: every scenario in `viewer-page`, `accounts`, `time-zone` and `listen-and-device-tokens` that mentions the page, and those of this change itself. On every page it checks: no error in the console, no policy violation, no request that goes elsewhere. `language`: every screen opened in the pseudo language, every string is in the catalogue. `layout`: every screen × two languages × three widths (375, 820, 1440) × light and dark, checking truncation, overlap, contrast, keyboard-only use, touch targets. The walk-through found four faults in the page at first, all fixed.
- The browser is Google Chrome; the headless Chromium already on this machine (`chromium_headless_shell-1243`, not the version CI downloads) also went through once, and all passed; on this machine it can play H.264, so the branch "cannot play H.264" was walked only with a deliberately broken file. The commands of the two CI jobs were rehearsed in a clean copy that holds only the files that will be committed. **Firefox was not tried**; Safari was tried only on the phone and the simulator described below.
- **The user walked through it with a phone** (task 4.2, 2026-11-30, Safari on an iPhone, through the route of §28.8). Four faults were reported; after the fixes the user looked again, and all were good:
  - The page had to be dragged to the right and down to be seen whole. The layout is not too wide: every screen was measured in the simulator's Safari (iOS 27.2, 402 px), and in the acceptance library too, and no element goes out of bounds. The most likely cause is that iOS zooms the page in on an input whose text is smaller than 16 px, and it does not zoom back after the login; this was not reproduced in the simulator (a tap by WebDriver does not trigger the zoom). The inputs were changed to 16 px (`--text-input`), and `touch-action: manipulation` stops zooming by repeated taps. One check was added to the walk-through's `layout`: at phone width an input with text smaller than 16 px fails.
  - A GIF showed only its first frame, still. The viewer now plays the GIF's original; if the original cannot be loaded, or the system asks for reduced motion, the thumbnail is shown. An animated WebP is still the first frame.
  - The icons for close, details and original were small and hard to hit: the area to press is 48 px and the icon 26 px, and they avoid the notch and the bar at the bottom.
  - There is no switch for light and dark: not added, it follows the system (decided by the user).
- A large video was measured separately (a 90 MB synthetic H.264): without pressing play, 1.2% was fetched in 3 seconds; when it is swiped away or closed during play, the request ends at once, and after that not one byte more. The sample clips in the walk-through are only 1 KB and could not show this.
- Development: `fotela serve --listen 127.0.0.1:8470 --origin http://localhost:5173`, and `npm run dev` in another terminal. The checks of origin, host name and cookie were not loosened anywhere for it, and were tried with `curl` as a proxy would send them (a cookie of a changed port is accepted all the same); it was not used for long in a browser.

### 32.6 Not done, not verified

- A phone turned sideways was not tried: the sidebar may be under the notch. The result of each step on the real phone was not recorded one by one, only the faults the user reported; the iOS version was not recorded. 
- CI (2026-11-30): the `web` job, macOS and Windows passed the first time, and on Linux the headless Chromium started and could play H.264. Fonts on Linux are wider than on macOS, so the walk-through found two more faults: the name in the top bar was squeezed narrow by the buttons; and the table header meant only for screen readers in the accounts table landed outside the table and made the page wider (reproduced here by widening the letter spacing, and fixed). CI has no HEIC decoder, so it takes the branch with the stand-in, and the name of the check says that no picture was tested.
- 100,000 photos were not tried: the DOM only grows and never shrinks, and when focus returns every page that was loaded is read again. Virtualisation is `web-virtualized-timeline`.
- `@tanstack/react-virtual` is a dependency that nothing imports yet, so it is not in the output.
- The bar at the top of the page that says the network is down is covered while the viewer is open.

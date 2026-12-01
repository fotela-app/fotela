# Design

## Context

Checked on 2026-11-30:

- The page is `index.html`, `app.css`, `app.js` through `include_str!`, each with a line in the route table, answered `no-cache`. The policy on every answer: `default-src 'none'`, scripts, styles, images, media and connections from `'self'` only.
- `tests/page.rs` checks the page by looking for ids and words in the files' text; nothing in the test suite runs the script. What was tried in a browser was tried by hand, headless.
- A change is accepted from a browser only from a known `Origin` with `X-Fotela-Request`; `--origin` adds one, and a loopback name does not make the server count as reachable from elsewhere.
- `/api/v1` covers the session, devices, libraries, the timeline, assets and changes. Accounts, first setup, time zones and the password have only their unversioned routes and are outside the version 1 promise (design 31.5).
- The present page uses no external code, and nothing in the repository needs Node.
- npm, resolved in an empty project on 2026-11-30: React 19.3, react-dom, TanStack Router 1.170, Query 5.108, Virtual 3.14 bring 19 entries in the lock file (first counted as 17), 18 MIT and 1 Unlicense (`isbot`); two of them (`@types/react`, `csstype`) are types and ship nothing. For the build, Vite 8.4, its React plugin and TypeScript 7.0 bring MIT, Apache-2.0, ISC (`picocolors`), BSD-3-Clause (`source-map-js`) and **MPL-2.0 (`lightningcss`, which Vite 8 requires)**. Tailwind 4.3 adds MIT packages and one BlueOak-1.0.0 (`graceful-fs`). Licences were read as npm reports them; nobody has read the texts.
- Checked again by `/team-build` the same day: linting with ESLint and simulating the browser with jsdom would bring CC-BY-4.0, Python-2.0 and CC0-1.0 and hold TypeScript back at 6.0. oxlint 1.96, happy-dom 21, vitest 5.1, playwright-core 1.65 and TypeScript 7.0 bring one BSD-2-Clause (`entities`) and, only in the optional wasm fallback of Tailwind, one 0BSD (`tslib`). TypeScript 7 has no `createSourceFile`, so a check cannot read the sources through it.
- Development against a running server (decision 6) was tried with `curl` as the proxy would send it: with `--origin http://localhost:5173`, a setup from that origin and host is accepted and its cookie has no host attribute; another origin is 403. Nothing needs relaxing.
- A `rerun-if-changed` on a folder that does not exist makes cargo rebuild the crate every time; on an empty folder that exists it does not, and files added or deleted are noticed. Tried in an empty crate.
- oxlint's `react/jsx-no-literals` (`noStrings`, `noAttributeStrings`) catches text children, literal attributes and template literals; it would also refuse `className`, so it cannot be used as it is for attributes.

## Goals / Non-Goals

**Goals:**

- At the cut-over a person loses nothing the old page did.
- `cargo build` and the Rust tests work on a machine without Node.
- A page that was not built cannot be released, and cannot pass for a tested one.

**Non-Goals:**

- Those listed as out of scope in the proposal.

## Decided by the user (2026-11-30)

- The stack (plan D20); the same repository; the output is not committed; a foundation before the timeline.
- The look and layout; a rail of icons between about 600 and 1100 px.
- The page re-reads when it gets the focus back. Following the changes feed while open can come later.
- Cloudflare is deferred.
- Styling is Tailwind 4 (decision 11).
- Licences: what ships in the bundle keeps to the list of `deny.toml`; tools that only run during the build have a list of their own, which adds MPL-2.0, ISC, BSD-3-Clause and BlueOak-1.0.0.
- A short walk in a browser runs in CI, on the Linux runner.
- Later the same day, asked by `/team-build`: the build-tool list also has BSD-2-Clause and 0BSD. The pages are swapped on the branch, walked there, and committed only when the walk passes; the user's own walk with a phone comes before the pull request is merged. The timeline keeps month headings and square tiles in this change.

## Decisions

Approved by the user on 2026-11-30.

**1. `crates/fotela/build.rs` embeds `web/dist`.** It writes a table of name, content type and `include_bytes!`, so nothing is added to the dependencies. `FOTELA_WEB_DIST` names another folder. With no output it embeds one small page saying the front end was not built and how to build it. With `FOTELA_REQUIRE_WEB=1` no output is an error: releases set it.

**2. A test says what it had.** In the manner of `FOTELA_TEST_HEIF`: with `FOTELA_TEST_WEB=works` the page tests fail when the embedded page is the stand-in; without it they say NOT TESTED. CI sets it on all three legs.

**3. CI: one `web` job on the Linux runner** installs with a frozen lock file and no install scripts, checks types, lints, runs the unit tests and the licence check, builds, and hands the output to the test legs, which wait for it. `cargo` steps are otherwise as they are. Workflow files can be pushed only over ssh from this machine.

**4. Addresses.** The assets have the hash of their content in their names and are answered `immutable` through one entry, `GET /assets/{file}`, from the embedded table and nowhere else; the document is `no-cache`. The application's own paths (`/photos/{slug}`, `/photos/{slug}/{asset_id}`, `/no-date/{slug}`, `/settings/{section}`, `/login`) are each an entry that needs nothing and answers with the document, which names no library and no account. No catch-all: an unknown path stays a 404, an unknown `/api/…` above all. A test holds the router's paths and the table to each other.

**5. The policy is not loosened.** Nothing is inlined (`assetsInlineLimit: 0`, no inline preload script), because neither inline script nor `data:` is allowed. Styles set from script go through the DOM, which the policy allows. Checked on the production build in a browser; the development server is not under this policy.

**6. Developing.** Vite's development server passes `/api`, `/t` and `/o` to a running `fotela serve --origin http://localhost:5173`. To be confirmed that the host and origin checks and the cookie work that way; no check is relaxed for it.

**7. Reading.** `/api/v1` where it has the thing, the unversioned routes for setup, accounts, time zones and the password. What comes back is typed by hand in one module, and a test against the real binary holds those types to the pinned answers. Queries are read again on focus, and any 401 clears everything held and shows the login form.

**8. English only, made so that a language is easy to add** (the user, 2026-11-30: other languages come later). Every string a person reads is a key in one typed catalogue, and a string written into a component fails the checks. Plurals are part of a message, and no sentence is put together from pieces. Dates, numbers and weekdays go through the browser's `Intl` with the catalogue's language, never by hand. Nothing in the layout depends on the length of an English word. A test runs the page with a made-up language of longer, accented strings: it finds what is not in the catalogue and what does not fit. Adding a language is then one more file and a way to choose it; neither is in this change.

**9. Cutting over.** The old page stays at `/` until the new one passes every scenario of `viewer-page` and the page scenarios of `accounts`, `time-zone` and `listen-and-device-tokens`. Then one commit serves the new one and deletes the three files. The two are never both served.

**10. What the drawings show and this does not do** is absent, not disabled: no Albums, Favourites, Tags, Archive, Trash, search or Upload until the change that makes each work.

**11. Styling: Tailwind 4**, with the canvas's tokens as its theme and its own palette switched off, so that a colour or a size that is not ours cannot be written. Reasons: several agents will build screens at once, and utilities in the component leave no shared stylesheet to collide in and no dead rules behind; dark and narrow variants sit beside what they vary; the output is a plain CSS file, which the policy allows. What is repeated (a button, a field, a tile) is a React component, not a class made of utilities. The alternative is CSS Modules, which Vite has built in: no added dependency, ordinary CSS, but names, dead rules and variants are ours to keep in order. Plain shared CSS, as in the drawings, is the weakest at this size. Nothing that ships differs: either way the result is one CSS file.

**12. What `/team-build` settled while writing the briefs** (2026-11-30):

- *Output* is `web/dist/page`; `web/dist/` is committed holding only a `.gitignore`, so the folder cargo watches always exists (see Context).
- *More addresses* than decision 4 named: `/no-date/{slug}/{asset_id}` (an undated photo opened) and `/more` (the phone's last tab). They are in `web/src/paths.json`, which the router's test and a Rust test both read.
- *Reading the language*: `t()` is a plain function over the one catalogue built in; changing language later means loading the page again. The catalogue is split by area, one file each, so screens can be built side by side. Its language is `en-GB`, as the drawings write dates and words.
- *What the server says* in an `error` is English and is shown as it is, marked as data, except the cases the page words itself: no answer, 429, a wrong login, 5xx.
- *Which library the settings are about* is `?library=` in the address. The time-zone page is offered only where that library has flagged photos and the person may write there.
- *Deep links*: an asset opened by its address is read from `GET /api/v1/assets/{asset_id}`; next and previous work once the timeline pages loaded hold it.
- *Scrolling is the document's*, with the top bar and the sidebar sticky. The place is kept by the page itself when pages are read again: Safari has no scroll anchoring to rely on.
- *Leaving out* from the drawings, besides decision 10: Watched folders and the count of devices per account (the present page has neither); albums in the details (the interface gives their ids only); editing anything in the details.
- *Types* are derived from shapes that exist at run time, and `web/walk/contract.ts` holds the shapes to the answers of the real binary.

**13. The old addresses go** (the user, 2026-11-30, after the walk): `/api/session`, `/api/libraries`, `/api/timeline`, `/api/libraries/{slug}/ops` and `/api/devices` were kept for the old page and have version 1 addresses the new page uses; no client was ever released that used them. Nine entries of the table; 39 are left. With the timeline's query gone, no route names its library in the query any more, and the guard no longer reads it there.

## Risks

- The new page must repeat behaviour that only exists as a script and as specs; `tests/page.rs` will not catch a lost detail. The scenarios are walked in a real browser on the production build before the cut-over, and by the user once.
- npm brings a supply chain the project has not had: exact versions, a frozen lock file, no install scripts, and updates as changes of their own.
- `deny.toml` does not see any of it; decision 3's check is the only guard.

## Open Questions

- None.

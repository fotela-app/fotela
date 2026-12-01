# Tasks

The groups are the shape of the work; the briefs in `briefs/` are how it is split (each item names its own). 4.2 is the user's and comes before merging.

## 1. Build and embedding

- [x] 1.1 `web/`: Vite, React, TypeScript, the three TanStack packages, the styling of decision 11, lint and unit tests; exact versions, frozen lock file [brief 01]
- [x] 1.2 `build.rs`: the embedded table, the stand-in page, `FOTELA_WEB_DIST`, `FOTELA_REQUIRE_WEB`; tests of each, and that a machine without Node builds [brief 02]
- [x] 1.3 Routes: the assets, the application's paths, their cache headers; the route table's tests; an unknown path and an unknown `/api/…` stay 404 [brief 15]
- [x] 1.4 The licence check (one list for the bundle, one for the build tools), and the notices of what the bundle contains [brief 01]
- [x] 1.5 CI: the `web` job, its output on the three legs, a short browser walk on Linux, `FOTELA_TEST_WEB=works` [leader] [brief 18]

## 2. The shell

- [x] 2.1 Tokens, light and dark, the top bar, the sidebar, the rail, the phone tabs [briefs 05, 06]
- [x] 2.2 The client of the interface, its types held to the real answers, re-reading on focus, 401 [briefs 04, 14]
- [x] 2.3 The typed catalogue (English), dates and numbers by its language, the check that no string is outside it, and the made-up language [briefs 01, 03, 17]
- [x] 2.4 Loading, empty and unreachable states; keyboard and focus [briefs 05, 06]

## 3. What the old page does

- [x] 3.1 Login, logout, first setup, the password, the warning for an unencrypted page [brief 07]
- [x] 3.2 Devices and accounts [briefs 08, 09]
- [x] 3.3 Time zones [brief 10]
- [x] 3.4 The dated and undated timelines, page after page [brief 11]
- [x] 3.5 The viewer: pictures, video and its fallback, Live Photos, the original; the details it can show from `GET /api/v1/assets/{asset_id}` [brief 12]

## 4. Cutting over

- [x] 4.1 Every page scenario of `viewer-page`, `accounts`, `time-zone` and `listen-and-device-tokens` walked in a browser on the production build; no console error, no policy violation, no request elsewhere [briefs 13, 14, 16, 17]
- [x] 4.2 The user walks it once, with a phone [the user] (2026-11-30: four things reported, three fixed, the theme stays the phone's; design 32.5)
- [x] 4.3 Serve the new page, delete the three files, rewrite `tests/page.rs` [brief 15]

- [x] 4.4 Remove the unversioned addresses that have a version 1 address (the user, 2026-11-30)

## 5. Docs and checks

- [x] 5.1 Chinese docs: `docs/design.md` (a new section, and section 16's stale lines), `HANDOFF.md`, the plan, `CLAUDE.md` (commands, the web slice), README (building) [leader] [brief 19]
- [x] 5.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace` with and without the front end built, `cargo deny check`, the front end's own checks, `openspec validate web-app-foundation --strict` [leader] [brief 19]

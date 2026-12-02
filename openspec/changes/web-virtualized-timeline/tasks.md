# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved. `web-app-foundation` comes before all of these.

## 1. Server

- [ ] 1.1 Months with counts; a month's items; the route table entries and their tests
- [ ] 1.2 An item's displayed proportions for each kind of file (JPEG with every orientation, HEIC, DNG, video, none known); checked against the thumbnails actually made
- [ ] 1.3 The pinned version 1 answers and the `app-interface` spec delta
- [ ] 1.4 Photos of different zones at a month's end: each is in exactly one month, and the counts agree with the items
- [ ] 1.5 Times at 100,000 synthetic assets, release build

## 2. Page

- [ ] 2.1 Justified rows by day: the layout as a pure function with its own tests
- [ ] 2.2 Virtualised months, estimated heights and scroll correction; tried on an iPhone with a synthetic 100,000 before the rest is built
- [ ] 2.3 Scrubber; the place in the URL; stepping across months in the viewer, and coming back; the undated timeline
- [ ] 2.4 Loading, empty and unreachable states; light and dark; phone and in-between widths
- [ ] 2.5 Keyboard: the grid, the scrubber and the viewer without a mouse
- [ ] 2.6 Headless walk of the production build at 100,000 synthetic assets, no console error and no policy violation; a manual iPhone Safari check by the user

## 3. Docs and checks

- [ ] 3.1 Docs, in English by `docs/AUTHORING.md`: the docs whose `applies_to` covers what this change touches (a new topic gets a new file under `docs/architecture/` and a line in `docs/README.md`), `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [ ] 3.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, the front end's own checks, `openspec validate web-virtualized-timeline --strict` [leader]

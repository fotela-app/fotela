# Tasks

Brief numbers in brackets (`briefs/NN-*.md`); tier after the number.

## 1. Index and core

- [x] 1.1 Two indexes (`asset_tag_tag`, `asset_favorite`), `SCHEMA_VERSION` 8 [01, leader]
- [x] 1.2 `favorite` on `TimelineRow`; collection page and ids by filter; albums and tags lists; tests [02, sonnet]
- [x] 1.3 `TimelineItem.favorite`; `Viewer::collection`, `collection_ids`, `albums`, `tags`, the collection cursor; tests [03, sonnet]
- [x] 1.4 `Instance::submit_batch` and `index::missing_assets`; tests [04, leader]

## 2. Routes

- [x] 2.1 `POST /batch`, `GET /assets`, `GET /assets/ids`, `GET /albums`, `GET /tags`: `table()`, handlers, `what_each_route_needs_is_exactly_this`, real-binary tests including a 5,000-asset batch with a lost answer [05, sonnet]

## 3. Page

- [x] 3.1 Api layer: shapes, queries, the single-operation mutation, the batch runner (chunks, retries, stop, resume) and its tests [06, sonnet]
- [x] 3.2 Selection store, selection bar in place of the top bar, the album and tag dialogs, progress and result [07, sonnet]
- [x] 3.3 Selection in tiles, the undated grid and the keys [08, sonnet]
- [x] 3.4 Selection in the dated timeline: day checks, ranges across unloaded months [10, sonnet]
- [x] 3.5 The viewer: favourite, add to album, tags, edit title, description, capture time [09, sonnet]
- [x] 3.6 Collection grid, Favourites, Tags, a tag, routes and navigation, the viewer stepping through a collection [11, sonnet; after 05, 08, 09; beside 10]
- [x] 3.7 Albums and an album: list, new, rename, delete, remove from album [12, sonnet]
- [x] 3.8 Browser walk `organise` and the contract's new routes [13, sonnet]

## 4. Docs and checks

- [x] 4.1 Docs, in English by `docs/AUTHORING.md`: `docs/architecture/serve-writes.md`, `app-interface.md`, `index.md`, `web-page.md`, `docs/design.md`'s map, `docs/plan.md`'s phase line, `share-albums`'s proposal (the read paths are here), `HANDOFF.md`, `CLAUDE.md` (walk `--only organise`) [leader]
- [x] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, the `equivalence` run, `npm run check`, `npm test`, `npm run build`, the full walk, `openspec validate web-organise --strict` [leader]

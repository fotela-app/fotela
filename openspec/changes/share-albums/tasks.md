# Tasks

Brief numbers in brackets; briefs are in `briefs/`.

## 1. Format (wave 1)

- [ ] 1.1 `album.share`, `album.grant`, `album.revoke` in `fotela-protocol` with golden tests; the journal operations listed in `docs/reference/on-disk-format.md` [01, leader]

## 2. Index (wave 1)

- [ ] 2.1 `album.shared`, `changed_at`, `changed_by`, table `album_grant`; `SCHEMA_VERSION` 9; `validate_op` and `apply_op` for the three operations and the stamp on every album operation; dump [02, leader]
- [ ] 2.2 Queries: an album's summary with sharing, albums shown to an account, whether an album or an asset is shown to an account, an album's library [02, leader]

## 3. Viewer (wave 1)

- [ ] 3.1 `Viewer` methods for one album by id, a page of it, the albums shown to an account, whether something is shown, and the asset detail as an outside account sees it [03]

## 4. Guard and routes (wave 1)

- [ ] 4.1 `Needs::Shown`, `Where::Album`, `Decision::AllowShown`, `Access`; the guard's lookup; `/t`, `/o`, `/api/v1/assets/{asset_id}` become `Shown(Asset)` [04, leader]
- [ ] 4.2 `/api/v1/shared`, `/api/v1/albums/{album_id}`, `…/assets`, `/api/v1/people`; members' album lists with `shared`, `people`, `changed`; page paths `/shared…`; `album.grant` to an unknown or disabled account refused [04, leader]
- [ ] 4.3 `what_each_route_needs_is_exactly_this` and the route walk know `reader or shown` [04, leader]

## 5. Tests with several accounts (wave 1)

- [ ] 5.1 Two writers, one album; trashing and restoring each other's uploads; a reader refused; a removed grant is 404 next time; a writer cannot hand a level on [05]
- [ ] 5.2 An album shown to an outside account: what it sees, what is 404, a change is 404, an asset taken out, one person revoked, the switch off and on, the album deleted, same bytes as a member, two accounts compared [05]

## 6. The page (wave 1)

- [ ] 6.1 "Shared with me": the list, one shared album, its viewer [06]
- [ ] 6.2 The share dialog on an album (switch, people added and removed) and who last changed it [07]

## 7. Docs (wave 1)

- [ ] 7.1 D22 and album grants in `docs/architecture/accounts.md`; the routes in `app-interface.md` and `serve.md`; the schema in `index.md`; the screens in `web-page.md` [08]

## 8. Taking an album whole (wave 2)

- [ ] 8.1 The `zip` dependency (`cargo deny check`), `GET /api/v1/albums/{album_id}/archive`, its test and docs [09, leader]
- [ ] 8.2 "Download album" in the album and shared-album screens [10]

## 9. The JPEG copy (wave 3)

- [ ] 9.1 `GET /api/v1/assets/{asset_id}/jpeg`, `copy` in the asset detail, its tests and docs [11]
- [ ] 9.2 "Save a JPEG copy" beside "Download original" in the viewer [12]

## 10. Checks

- [ ] 10.1 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, the equivalence run, HEIC tests with the decoder, `cargo deny check`, `npm run check` and `npm test`, the walk, `openspec validate share-albums --strict` [leader]

# Tasks

Briefs are in `briefs/`; the number after an item is its brief, the tier is the card's.

## 0. Spike (gates every brief)

- [x] 0.1 Build `interim.rs` (task 3.1) far enough to send one `104` from a test route, and run: raw-socket order with and without `Expect: 100-continue`, keep-alive after it, a request that is not an upload; one `104` through Caddy with `curl -v`; an early `200` while a 50 MiB body is still being sent, directly and through Caddy (does the client read it, or see a reset?). Results into design decisions 10 and 18; only then are briefs written. **[leader]**

## 1. Store: uploads in staging

- [x] 1.1 `fotela-store`: an `UploadId` (128 random bits, hex) and uploads as `u-<id>.upload` + `u-<id>.json` in `originals/<slug>/.staging/`: create, append at an offset, flush and record the state (`atomic_write`), read the state, cut back to the recorded offset, list, turn a complete upload into a `Staged`, remove; refused for an external library. `clear_staging` keeps `u-` files and removes everything else. `find_original(lib, hash)`. Unit tests, including that `list` never yields an upload and that an open keeps an upload but not an `s-` file. **[01; sonnet]**

## 2. Core: importing held uploads and sweeping

- [x] 2.1 `Instance::import_uploads(lib, units)`: turn each complete upload into a `Staged` through the store and run the import's batches from there (stage one skips the copy), sources kind `upload` (`import` keeps `dir`), one outcome per upload, purged content skipped, nothing about an upload an `Err` (design 20), state files removed only after the batch's sidecars and index are written (design 27). Verify with `an_uploaded_file_is_the_asset_importing_it_gives` and `a_held_pair_becomes_one_asset_with_its_live_video`. **[02; leader: import write order]**
- [x] 2.2 The sweep (at `serve` start and hourly, through the writer): cut each upload back to its recorded offset, import complete uploads not yet imported, import a complete half alone after 24 h, remove incomplete uploads untouched for 7 days and bytes without a state file, and give a state file whose bytes are gone its original's sidecar (design 27, `find_original`, the `repair --adopt-orphans` path). The times come from `FOTELA_DEBUG_TUNING` in tests. Verify with `a_complete_upload_is_imported_after_a_restart`, `a_lonely_half_is_imported_alone_after_a_day`, `an_abandoned_upload_is_removed_after_a_week` and `an_original_whose_sidecar_was_not_written_is_adopted`. **[03; sonnet]**

## 3. Server: the interim response

- [x] 3.1 (finishes 0.1) `crates/fotela/src/interim.rs`: an axum `Listener` over `TcpListener` whose `InterimStream` accepts each write whole and writes queued interim heads ahead of hyper's next bytes; a connect-info type with the peer address and the handle, replacing `ConnectInfo<SocketAddr>` in `login.rs` and `devices.rs`. Raw-socket tests: with and without `Expect: 100-continue`, keep-alive after an upload, a request that is not an upload. **[leader: hard to see wrong in review]**

## 4. Server: routes

- [x] 4.1 `auth::Route` gains `body: Body::{Json, File, Empty}`; every existing entry is `Json`; the guard checks the body kind instead of JSON for every change; `OPTIONS` stays a change and the preflight is a route for devices. Update `what_each_route_needs_is_exactly_this`. Verify with `routes_that_take_json_still_refuse_anything_else`. **[04; sonnet]**
- [x] 4.2 `crates/fotela/src/upload.rs`: `OPTIONS`, `POST`, `HEAD`, `PATCH`, `DELETE` and `has` as design "Routes" says: headers, the one `104`, streaming into staging from a spawned receiving task with a flush every 16 MiB, the newer request winning, the known-hash answer, the hash check, the group hold, the limits (length required, `Upload-Limit`, free space, 8 at once), the import through `Writer::run`, the outcome headers, the log line naming account and device. Upload ownership decided in `auth::decide`. **[05 routes, 06 `has` and the sweep's schedule; sonnet]**

## 5. Tests across the pieces

- [x] 5.1 `crates/fotela/tests/upload.rs` against the real server: every scenario of the `upload` spec delta not already covered by 2.x and 3.1, including upload-versus-import equality over the test corpus, the 60% resume, a reader, nobody, an external library and another account. **[07; sonnet]**
- [x] 5.2 `crates/fotela/tests/crash.rs`: kill the real binary mid-body and between the last byte and the import, with new `FOTELA_FAILPOINT`s. **[08; leader]**
- [x] 5.3 By hand, once: Caddy in front of `serve`, `curl -v` shows the `104` passed through; nginx in front, note what happens. Results into design §30. **[09; leader]**

## 6. Review

- [x] 6.1 Security review of the guard change, the routes and uploads in staging: who can store bytes, where, how many, and what a path in a header can reach. **[10; leader]**

## 7. Docs and checks

- [x] 7.1 `docs/design.md` §30 (Chinese): the routes, the headers, uploads in staging, the `104` wrapper and why, the proxies; `HANDOFF.md`; `CLAUDE.md` (the `serve` rule's third item, the architecture paragraph, the test count); the plan's 3.2; `push-to-server`'s proposal (the route moved here). **[11; leader]**
- [x] 7.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate upload-api --strict`. **[11; leader]**

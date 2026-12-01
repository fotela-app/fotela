# Tasks

Each group becomes one brief (number and tier in brackets). Briefs are written once this list is approved.

## 1. Grouped submission [brief 01, leader]

- [x] 1.1 `Instance::submit_group` in `ops.rs` as design decision 2; `submit` is its one-item case
- [x] 1.2 Failpoint before the append (`op.validated`) beside the existing `op.appended`
- [x] 1.3 Tests in `fotela-core/tests/journal.rs`: the same `op_id` twice in a group is one record; `album.create` then `album.add` in one group; one refused among several takes no `seq`; a group is one flush
- [x] 1.4 `equivalence` submits random groups; the long run (`--ignored`, ~14 min)
- [x] 1.5 The "in use" message says a running `fotela serve` holds the directory (`instance.rs`)

## 2. Writer thread [brief 02, opus; after 01]

- [x] 2.1 `fotela-core/src/writer.rs`: owns the `Instance`, takes what is queued, one `submit_group` per library, answers each request; runs a closure on the same thread
- [x] 2.2 Fail-stop: after a failure that is not a rejection, every later request is refused and the caller can tell
- [x] 2.3 Tests: 100 requests queued behind a held writer are one flush with consecutive `seq`; a lone request is answered without waiting; a rejection does not stop the writer

## 3. A viewer beside the writer [brief 03, sonnet]

- [x] 3.1 `Viewer::beside(&Instance)`: own store handle and read-only connection, no lock; sees each commit
- [x] 3.2 Test: a viewer beside a writer shows an asset as trashed right after the writer records `asset.trash`

## 4. Time zones in groups, months, zone names [brief 04, sonnet; after 01 and 03]

- [x] 4.1 `time_zone::run` submits in groups of up to 500; same records, same order, same report
- [x] 4.2 Months with flagged assets and their counts; the zone names of the compiled-in database
- [x] 4.3 Tests: 1,000 flagged assets are at most 10 flushes; the months and counts; the existing time-zone tests unchanged

## 5. The write route [brief 05, opus; after 02 and 03]

- [x] 5.1 `serve` takes an `Instance`, builds the writer and the viewer; `main.rs` opens as writer and prints recovery notes; exit 1 on fail-stop
- [x] 5.2 The guard for requests that are not GET or HEAD (origin, header, JSON)
- [x] 5.3 `POST /api/libraries/<slug>/ops` with its error mapping; `asset.purge` refused
- [x] 5.4 Test harness: `Server` can post; tests against the real binary for every scenario of `write-api` that needs no crash
- [x] 5.5 The two tests in `tests/serve.rs` whose meaning flips: serving changes nothing but `derived/` when nothing is posted and keeps every other command out; a missing index is rebuilt at start

## 6. Time-zone routes [brief 06, sonnet; after 04 and 05]

- [x] 6.1 `GET /api/time-zones`, `GET` and `POST /api/libraries/<slug>/time-zone`
- [x] 6.2 Tests against the real binary: a month converted, preview changes nothing, an unknown zone is 400, other months untouched

## 7. The picker in the page [brief 07, sonnet]

- [x] 7.1 The "Time zones" tab, months, zone field, preview, apply; shown only when there are flagged assets; no inline script or style

## 8. Crash cases and the real library [leader; after 05 and 07]

- [x] 8.1 `crash.rs`: the server killed at `op.validated` records nothing; killed at `op.appended` the record is applied at the next start
- [x] 8.2 Headless-browser walk of the picker on a synthetic library
- [x] 8.3 On a clone of the acceptance library: the route and `fotela time-zone` give the same journal records for the same range, compared numerically

## 9. Docs and checks [leader]

- [x] 9.1 Chinese docs: `docs/design.md` (2.2, 6.5, 16, a new section), `HANDOFF.md`; `CLAUDE.md` and `openspec/config.yaml` (the replaced rule, the commands)
- [x] 9.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate serve-write-ops --strict`

# Tasks

## 0. Before anything changes

- [x] 0.1 Add `jiff` 1 (default features off; `std`, `tzdb-bundle-always`) to the workspace and to `fotela-core`; verify `cargo deny check` passes with no `deny.toml` change and record the crates it adds [leader] — 6 crates added (jiff, jiff-core, jiff-static, jiff-tzdb, portable-atomic, portable-atomic-util); cargo deny passes
- [x] 0.2 Make an APFS clone of the acceptance library's data directory under `target/` for task 4.1, and record a manifest of its `originals/` and `meta/` and the length of each library's journal, so the real run never touches the acceptance library itself [leader]

## 1. Reading the index

- [x] 1.1 Read-only queries in `fotela-index/src/query.rs`: primary blobs of a library by original name and size, an asset's current values (capture time, its EXIF capture time, description, place, favourite, tags), assets of a library carrying a tag; unit tests [brief 01]

## 2. Reading a Takeout folder

- [x] 2.1 Sidecar parsing: the fields of design decision 5, lenient, with unit tests for each field missing, malformed JSON, `favorited` absent, `geoData` 0,0 [brief 02]
- [x] 2.2 Pairing media files with sidecars within one directory by the five rules of design decision 4, with a table-driven unit test covering every rule, `metadata.json`, and two files competing for one shortened sidecar [brief 02]
- [x] 2.3 The `takeout` run: walk, match by name and size then content hash, decide once per asset in path order, the rules of decision 6, submit with actor `takeout`, the report of decision 13 with the hints of decision 9; tests in `fotela-core/tests/takeout.rs` for every scenario of the `takeout` spec (dry run changes nothing, content mismatch, each naming rule end to end, upload time, EXIF date kept, EXIF place kept, favourite never turned off, decided once, second run records nothing, interrupted run completes, Takeout folder unchanged, the month hint) [brief 03]

## 3. Time zones and the commands

- [x] 3.1 The `time-zone` run of design decision 10 with `jiff`'s bundled database; tests in `fotela-core/tests/time_zone.rs` for every scenario of the `time-zone` spec (summer and winter in America/New_York, a date range, changed since, unknown zone refused before anything, dry run, second run converts nothing) [brief 04]
- [x] 3.2 `fotela takeout` and `fotela time-zone` in the CLI with `--apply`, `--json` and the human report; `serve` running makes them exit with "in use"; tests in `crates/fotela/tests/takeout.rs` against the real binary [brief 05]

## 4. Check against real data

- [x] 4.1 On the clone of 0.2 with `src1/` as the Takeout folder: dry run, then `--apply`, then again. Record the counts; verify the second run records nothing; `verify --full` clean; `originals/` and `meta/assets` unchanged (only journal segments added); `src1/` unchanged. For the assets dated, check numerically against the 384 dated photos' pattern that the hints say −04:00 / −06:00 for the months that have them. Do not print any time, place or caption of a real photo [leader] — 957 of 958 matched; 42 capture times recorded, all within a day of upload (scans), so also tagged `date near upload` (user decision during this task); 126 journal records; second run records nothing; truth files and src1/ unchanged; verify clean. Only month 2014-06 was tagged; its hint was borrowed from 2018-08 (−04:00)
- [x] 4.2 `time-zone America/New_York` on the clone over the hinted months: converted count, and that no asset changed outside the range [leader]
- [x] 4.3 `cargo test --release -p fotela-core --test equivalence -- --ignored` (journal handling is touched through `submit`) [leader]

## 5. Docs and checks

- [x] 5.1 Chinese docs: a new section of `docs/design.md` (the commands, the naming rules, what is recorded and when, UTC and the tag, the hints, jiff), `HANDOFF.md` (next step 2 done, how to run it on the real Takeout, what is unverified), the plan's P1b Takeout line, `CLAUDE.md` (the two commands) [leader]
- [x] 5.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings` (and for `x86_64-pc-windows-msvc` on `fotela-core`'s dependencies where it builds), `cargo test --workspace`, `cargo deny check`, `openspec validate takeout-metadata --strict` [leader]

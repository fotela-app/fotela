---
title: Testing
status: current
last_reviewed: 2026-12-27
applies_to: [crates/*/tests/integration.rs, crates/fotela-core/tests/, crates/fotela/tests/, crates/fotela-store/tests/, crates/fotela-media/tests/, crates/fotela-protocol/src/, web/walk/]
---

# Testing

## 12. Testing guide

The commands to run are in `CLAUDE.md` ("Commands"). This guide says what each kind of test is for, where it lives and what it can and cannot show. Test names are sentences that state the property (`thumbnails_come_out_upright`). A test for one platform is gated with `cfg`, never skipped at run time. A test that depends on an external tool reports what it actually exercised: a skip must not read as a pass.

### Where the tests are

| Place | What it holds |
|---|---|
| `#[cfg(test)]` modules in `crates/*/src/` | Unit tests of one module, including the golden tests of `fotela-protocol` (golden tests and the frozen fixture, below) |
| `crates/fotela-store/tests/` | The store: the plaintext store, the external (read-only) store, the combined `Stores`, the file system probe, the backup set and restic |
| `crates/fotela-media/tests/` | Metadata extraction against the real encodings in `fixtures/` (their origin is in `fixtures/README.md`), and the known DNG |
| `crates/fotela-sources/tests/` | What the crate of the other photo services may not do: depend on another crate of fotela, write a file, open a connection |
| `crates/fotela-core/tests/` | The core on a real data directory, with a deterministic environment: import, journal, rebuild, verify, merge, scan, watch, uploads, trash, backup, accounts, leases and lock modes, the changes feed, the importer from another photo service (`bring.rs`) and the rules every one of its sources keeps (`source_kit.rs`). `common/mod.rs` makes the sandbox |
| `crates/fotela/tests/` | The real binary: the command line, the HTTP server, crashes, locking, listening, backup, the page. `common/mod.rs` holds the harness (`Cli`, `Server`, `Reply`, `item_named`) |
| `crates/fotela-raw/tests/` | The DNG helper program |
| `web/src/**/*.test.ts(x)` | The page's logic and components (vitest in a fake browser, `npm test`) |
| `web/walk/` | The walk: a real browser on the real binary (the server, the routes and the page, below) |

Each crate's files under `tests/` are one test program, `tests/integration.rs`, which declares each of them as a module (`mod view;`), and `Cargo.toml` says `autotests = false`. With a program for each file, cargo linked the crate and all its dependencies once a file, 137 test programs in all, which was most of a CI build; now there are 41. A test's name in the program starts with its file (`view::thumbnails_come_out_upright`): `cargo test -p fotela-core --test integration view::` runs one file. A few files stay programs of their own, each a `[[test]]` in its crate's `Cargo.toml` with the reason: `smoke` (run again with a release build), `page` and `embedding` (run alone when only `web/` changed), and `equivalence` (its long run is a release build). A new file is a `mod` line in `integration.rs`: `crates/fotela/tests/test_programs.rs` fails while a file is in neither.

`fotela-media` has a `testkit` feature (`crates/fotela-media/src/testkit.rs`) that builds tiny synthetic JPEG, PNG, MOV and MP4 files, plus the HEIC and video clips used by the thumbnail tests (`testkit::CLIP_*`). They carry real, standard-conforming metadata but, apart from the builders meant for thumbnail tests, no decodable pixels, which is all importing needs. `crates/fotela/examples/sample_photos.rs` makes a synthetic library for the walk. Nothing in the repository comes from a camera or a phone: real photos find bugs that synthetic files do not, so decoding is also checked by hand against a private acceptance library, which is never committed.

### Storage interface conformance

`fotela-store/src/conformance.rs` is one set of black-box tests of the `BlobStore` / `MetaStore` interfaces (`run_all`), of a read-only blob store (`read_only`), of the derived store (`derived`), of uploads (`uploads`) and of the search vectors (`vectors`). They are exported as functions: the plaintext store and the encrypted one call the same ones, and the external store calls `read_only`.

### Rebuild equivalence

`crates/fotela-core/tests/equivalence.rs` is the central property: after any sequence of imports, operations (all of them), purges, merges, restarts and index losses, the canonical dump of the live index equals the dump of an index rebuilt from the truth files. A merge rebuilds the index, so the live index is compared with a rebuilt one right before each merge. The random generator is home-made and does not shrink a counterexample. A short run is part of `cargo test`; the long one, four runs side by side, is not run by default: `cargo test --release -p fotela-core --test equivalence -- --ignored`. `follow.rs` is the same kind of test for the changes feed: following the feed equals reading everything. This property is why a sidecar becomes rows only through `put_sidecar` and a journal record only through `apply_record`.

### Crash injection

`FOTELA_FAILPOINT=<name>` (`crates/fotela-core/src/failpoint.rs`, `ALL` lists every point in the order a run passes them) makes the process exit at once with code 86; `<name>@<n>` does it the n-th time, and `<name>:pause=<ms>` waits there instead (for the tests of signals). `crates/fotela/tests/crash.rs` kills the real binary at each point of an import, an operation, a purge, a re-extraction, a merge, a scan, and (in other files) the trash, uploads, watched folders and backup, then asserts that `verify` reports nothing or only what `repair` or the next run heals. Each import point is taken through two paths: running the import again, and only repairing. `every_failpoint_of_a_merge_is_one_these_tests_reach` keeps the list and the tests together.

It only simulates a killed process, not a power cut: it checks that the order of writes can be recovered, and it cannot check that each flush really reached the disk. Windows cannot fsync a directory, and no test can show what a lost directory entry looks like there (design §25).

### Golden tests and the frozen fixture

The golden tests of `fotela-protocol` (sidecar bytes, journal lines, the account document with devices, the backup tags, the trash run document) compare the bytes written with bytes checked in. They guard the on-disk format (`docs/reference/what-must-never-change.md`): a change that makes one fail changes the format.

`crates/fotela/tests/fixtures/plain-v1/` is a data directory written once on macOS and checked in byte for byte (`.gitattributes` marks it `-text`). Every platform's tests copy it, rebuild the index from it and serve it (`fixture.rs`); `plain-v1.dump` is the canonical dump of the index of that run. It is never regenerated or reformatted: if a change cannot read it, the change is wrong. A new format feature gets a new folder beside it (`fixtures/README.md`).

### The photo worker

`crates/fotela-worker/src/front/tests.rs` and `src/session/tests.rs` run it against stand-in decoders; `tests/integration.rs` runs the program with real photos and compares every result with the one made here, byte for byte. Two things show only on Linux: `nothing_a_session_started_outlives_it` looks for a process that made itself independent there alone, and a run in a container with a read-only file system and no network shows that the worker writes only in `--data` and connects to nothing.

### The tests that need an external program

HEIC, DNG, video, faces, backup, NFS and the page depend on something that is not always there. Without a variable the tests report what they found and pass; with it, they fail when the environment is not as stated, so a pass cannot be vacuous.

| Variable | Makes fail |
|---|---|
| `FOTELA_TEST_HEIF="included=works,ffmpeg=works"` (`name=works` or `name=refused`) | a named HEIC decoder that is not a working candidate (`FOTELA_HEIF_DIR` names the bundle's folder, absolute) |
| `FOTELA_TEST_VIDEO=included=works` | the video tests when the bundled ffmpeg is missing or does not take the right frame (`FOTELA_VIDEO_DIR`, absolute) |
| `FOTELA_TEST_RAW=works` | the DNG tests when `fotela-raw` is missing |
| `FOTELA_TEST_FACES=included=works` (`included`, `sface` or `edgeface`; `works` or `refused`) | the face tests when `fotela-faces` or a named model is missing or fails its check on the known photographs; `included` is the helper with both SFace and EdgeFace (`FOTELA_FACES_DIR`, absolute, names the folder holding `fotela-faces` and `fotela-face-models/`). Without EdgeFace the tests of another model, of a downloaded one among them, say NOT TESTED |
| `FOTELA_TEST_BACKUP=works` | the backup tests when restic is missing (`FOTELA_BACKUP_TOOL_DIR`, absolute) |
| `FOTELA_TEST_SEARCH=works` | the tests of the real search helper and pack when `fotela-search` or the pack is missing or fails its check (`FOTELA_SEARCH_DIR`, absolute, names the folder holding `fotela-search`; `FOTELA_SEARCH_MODELS` the models folder with `eg2q8`, `eg2` or both installed; each one there is tested) |
| `FOTELA_TEST_WORKER=works` | the comparison with the real photo worker (`crates/fotela/tests/workers.rs`) when `fotela-worker` is not beside `fotela` (`FOTELA_WORKER_DIR`, absolute, names another folder) |
| `FOTELA_TEST_DOWNLOAD=works` | the one download test that goes out to the network, through the system's certificates (`crates/fotela-search/src/download.rs`); without it it says NOT TESTED |
| `FOTELA_DEBUG_TUNING` | nothing: it is how a test makes a cost or a wait small (`crates/fotela/src/main.rs` lists the names). A password hash and a new keyring cost next to nothing in the tests' `Cli` and `Sandbox`; a release build ignores the keyring's (`keyring_costs_nothing`) |
| `FOTELA_TEST_ENCRYPTED=1` | nothing by itself: the test data directories are encrypted ones. Run it with nextest's profile `encrypted`, which names the files and tests that such a directory can make a difference to (`.config/nextest.toml` says how to choose) |
| `FOTELA_TEST_WEB=works` | `crates/fotela/tests/page.rs` when the stand-in page is embedded instead of the built one |
| `FOTELA_TEST_ORIGINALS=1`, with `FOTELA_TEST_ENCRYPTED=1` | nothing by itself: every original goes to a stand-in S3 storage inside the test program. Run it with nextest's profile `stored`; what that leaves out and why is in `.config/nextest.toml` |
| `FOTELA_TEST_NFS=works` (with `FOTELA_TEST_NFS_DIR`, optionally `FOTELA_TEST_NFS_DIR_B`) | the NFS tests in `crates/fotela/tests/nfs.rs`; without it they print `NOT TESTED`. `scripts/test-nfs.sh` sets this up on Linux as root |

Test binaries run from their crate's folder, so a path in these variables must be absolute. CI sets `FOTELA_TEST_RAW` and `FOTELA_TEST_WORKER`, and `FOTELA_TEST_BACKUP` with restic fetched by `scripts/fetch-restic.sh`; it has no HEIC decoder, so the HEIC tests there prove nothing. On Linux that restic goes through `scripts/restic-for-tests.sh <folder of the real one> <output-dir>`, whose new repositories open at once; locally it makes the backup tests about three times as fast, and they pass without it. The release workflow runs the workspace tests again with the shipped helpers (`FOTELA_TEST_*=works`). Neither fetches the face models or the search model yet, so the face and search tests there print NOT TESTED (see [faces](../architecture/faces.md) and [search](../architecture/search.md)).

### The server, the routes and the page

- `crates/fotela/tests/accounts.rs` walks every route as every kind of person; `what_each_route_needs_is_exactly_this` pins what each entry of the route table needs, and a new route needs a line in it. `guard.rs`, `login.rs`, `devices.rs`, `listen.rs` and `proxy.rs` cover the checks in front of the routes. `outside.rs` signs people in with a sign-in service made in the test, with keys of its own.
- `app_interface.rs`: `version_1_answers_have_exactly_these_fields` pins every version 1 answer field by field.
- `crates/fotela/tests/smoke.rs` is the only release-build test: a whole first use of the binary (import, verify, rebuild, serve). CI runs it as the last step with `cargo test --release -p fotela --test smoke`.
- The page's checks: `npm run check` (types, lint, no string outside the catalogue), `npm test`, and `npm run licences`. The router tests and the Rust tests both hold the page's addresses to `web/src/paths.json`.
- **The walk** (`web/walk/`): Node runs TypeScript directly, `playwright-core` drives a real browser against the real binary and a production build of the page, on a synthetic library. `node walk/run.ts --bin ../target/debug/fotela --channel chrome [--only <names> | --except <names>]` runs it (names separated by commas; a name that is no walk is refused); the scenarios are in `web/walk/scenarios/` (`accounts`, `app`, `backup`, `console`, `devices`, `duplicates` (on photos made by `crates/fotela/examples/similar_photos.rs`), `language`, `layout`, `login`, `organise`, `outside` (with a sign-in service of its own, `web/walk/service.ts`), `timeline`, `trash`, `upload`, `viewer`, `zones`), and `contract` (`web/walk/contract.ts`) holds every shape in `web/src/api/` to the real answers, with a field more or fewer not allowed. On every page it checks for no error in the console, no policy violation and no request that goes elsewhere; `layout` also checks truncation, overlap, contrast, keyboard-only use and touch targets in two languages, three widths and light and dark. It takes about four minutes. CI runs it on Linux with a headless Chromium, in two legs side by side ([CI and releases](ci-and-releases.md)). Firefox and Safari are not part of it.

### Platforms, scale and what is not tested

- **Platforms**: CI runs on Linux, macOS and Windows (design §25). `crates/fotela/tests/windows.rs` (`#[cfg(windows)]`: long paths, reserved names, names ending in a dot or a space) runs only on the Windows machine, and `case.rs` (names that differ only in case) only on Linux; the Windows code cannot be compiled on the Mac. NFD file names on macOS have no test of their own.
- **Scale**: `cargo run --release -p fotela-core --example bench -- rebuild 100000 100000` times a rebuild on synthetic sidecars and records. Measured on 2026-11-27, a rebuild of 100,000 assets plus 1,000,000 records took 28.1 seconds (later 38.9 after the changes feed's tables, measured 2026-11-30), within the one minute of design §8.2. The end-to-end acceptance on 10,000 real photos is not done as an automated test.
- **Whether `verify` detects things**: every kind of damage `verify` reports (a missing original, a truncation, a silent one-bit change, an orphan, a bad sidecar, a duplicate `asset_id`, a changed sealed segment, a missing record or whole segment, a bad line in the current segment, a changed or incomplete index) is built one by one in `crates/fotela-core/tests/verify.rs` and asserted to be reported, and the disk is asserted unchanged by `verify`.
- **Whether the tests themselves work**: this was checked by hand with deliberate breakages (for example deleting the sidecar first on a purge, or a commit that overwrites an existing file), each of which made a test fail. It is not systematic mutation testing.
- **Not tested**: power cuts; NFS and SMB beyond the opt-in NFS tests above; a real iPhone; a real sync tool; a camera's or phone's own files in the repository.

---

# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

fotela is a file-first personal photo library: a Rust workspace (edition 2024, MSRV 1.91) with a CLI and a web timeline that can record what a person decides.

- `HANDOFF.md` — current state, next steps, what is unverified, what is on this machine. Read it first when it exists. It is the maintainer's working notes and is not in the repository (git-ignored, like `AGENTS.md`, `.claude/`, `.agents/` and the OpenSpec `briefs/` folders).
- `docs/README.md` — the index of every doc, one line each: read it, then open only the docs the task needs (the table under "Where to look" below is the short version). Docs are in English and follow `docs/AUTHORING.md`; a doc changes in the same change as the code its `applies_to` names.
- `docs/plan.md` — why, the decision table D1–D24, phases, risks. Local only, git-ignored like `docs/plans/`: public docs and code may cite its D and P numbers but never link to it. On formats and interfaces `docs/reference/` and `docs/architecture/` win over it.
- Code comments cite "design §N": `docs/design.md` maps each number to the file that holds it now.

## Commands

```sh
export PATH="$HOME/.cargo/bin:$PATH"     # cargo is not on the default PATH on this machine

(cd web && npm ci --ignore-scripts && npm run build)                # the page (Node 24); without it cargo builds a stand-in page
cargo build --release
cargo test --workspace                                              # about 1530 tests, a few minutes with restic
cargo nextest run --workspace                                       # the same, all test programs at once, as CI runs them (brew install cargo-nextest; settings in .config/nextest.toml)
cargo test -p fotela-core --test integration view::                 # one integration test file (each crate's are one program, tests/integration.rs)
cargo test -p fotela-core --test integration view::thumbnails_come_out_upright   # one test by name
cargo test -p fotela-media heif -- --nocapture                      # unit tests of one module
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --all
cargo deny check                         # licence allow-list and advisories; CI runs it
```

Slow, not run by default:

```sh
cargo test --release -p fotela-core --test equivalence -- --ignored   # ~16 min property run
cargo run --release -p fotela-core --example bench -- rebuild 100000 100000
```

The HEIC tests pass vacuously when no decoder is present. State what the environment has and they fail if it is not so:

```sh
FOTELA_HEIF_DIR=$PWD/target/release/fotela-heif FOTELA_TEST_HEIF="included=works,ffmpeg=works" cargo test -p fotela-media heif   # absolute path, as for video
FOTELA_BACKUP_TOOL_DIR=$PWD/target/release/fotela-backup FOTELA_TEST_BACKUP=works cargo test --workspace   # the backup tests (about 3 min more); without restic they print NOT TESTED
FOTELA_TEST_RAW=works cargo test --workspace   # fails if the RAW helper is not exercised
FOTELA_VIDEO_DIR=$PWD/target/release/fotela-video FOTELA_TEST_VIDEO=included=works cargo test --workspace   # absolute path: test binaries run from their crate's folder
FOTELA_FACES_DIR=$PWD/target/release FOTELA_TEST_FACES=included=works cargo test --workspace   # the face helper and both models (scripts/fetch-face-models.sh, scripts/convert-edgeface.sh); without them the face tests print NOT TESTED
FOTELA_SEARCH_DIR=$PWD/target/release FOTELA_SEARCH_MODELS=<models folder with eg2> FOTELA_TEST_SEARCH=works cargo test --workspace   # the search helper and its pack (scripts/build-search-pack.sh, or downloaded); without them the search tests print NOT TESTED
FOTELA_TEST_DOWNLOAD=works cargo test -p fotela-search download   # the one download test that goes out to the network
```

The front end (`web/`, design §32; from that folder):

```sh
npm run dev            # http://localhost:5173, passing /api, /t and /o to a running `fotela serve --listen 127.0.0.1:8470 --origin http://localhost:5173`
npm run check          # types, lint, no string outside the catalogue; check:files -- <files> reports only those
npm test               # vitest; npx vitest run src/screens/Viewer.test.tsx for one file
npm run licences       # every package: what ships keeps to deny.toml, build tools to a list of their own
npm run build          # into web/dist/page and web/dist/guest (the guests' page), which cargo embeds: build fotela again after it
node walk/run.ts --bin ../target/debug/fotela --channel chrome [--only|--except viewer,trash,organise,backup,login,family,join,sharing,people,collect,collect-share,zones,devices,app,console,faces,language,layout,timeline,upload,contract]   # a real browser on the real binary; --only/--except take names separated by commas
FOTELA_REQUIRE_WEB=1 cargo build                       # fails when the page was not built (releases, CI)
FOTELA_TEST_WEB=works cargo test -p fotela --test page # fails when the stand-in is embedded; without it those tests say NOT TESTED
```

Running the program (every command, the data-directory variables `FOTELA_CACHE`, `FOTELA_LOCK`, `FOTELA_FS_CHECKS`, and building the HEIC, video and restic helpers) is in `docs/guides/running-fotela.md`; CI, which platforms are tested where, and making a release are in `docs/guides/ci-and-releases.md`. Every command takes `--json`. Exit codes: 0 fine, 1 a problem found in the data, 2 usage or environment.

## Architecture in brief

Two things are the truth: the originals (`originals/<slug>/YYYY/MM/<time>-<hash8>.<ext>`) and the files under `meta/<slug>/` (one JSON sidecar per asset, written by the importer; and the journal, append-only JSON Lines in sealed segments chained by hash, holding everything a person decides). `db/index.db` (SQLite) and `derived/` (thumbnails) are caches: the index is a deterministic function of sidecars + journal, has no migrations (a schema change bumps `SCHEMA_VERSION`, now 18, and rebuilds) and can be deleted.

Layers: `fotela-protocol` (formats, no IO) ← `fotela-store`, `fotela-media`, `fotela-index` ← `fotela-core` ← `fotela` (CLI and HTTP). `fotela-sources` (reading another photo service) depends on `fotela-protocol` and on no other crate of fotela; `fotela-core` depends on it. `fotela-raw` is a separate program, the only crate that may depend on the LGPL `rawler`. Code above `fotela-store` never sees a path inside the data directory, only opaque `Locator`s and `SidecarKey`s. A sidecar becomes rows only through `fotela_index::put_sidecar` and a journal record only through `fotela_index::apply_record` (the `equivalence` test holds live index == rebuilt index). Import writes in a fixed order: content flushed in staging → renamed into place → sidecar (the commit point) → index; `crates/fotela/tests/crash.rs` kills the real binary at each failpoint. `serve` holds the data directory alone and hands its `Instance` to one writer thread (`fotela-core/src/writer.rs`); reads go through `Viewer`. The decoders (HEIC, video, DNG) and restic are separate programs that ship beside the executable; each decoder is used only after it decodes an embedded known file correctly.

### Where to look

| Working on | Read |
| --- | --- |
| The truth/cache split, the layers, the overall shape | `docs/architecture/overview.md` |
| The on-disk format, identifiers, what must never change | `docs/reference/on-disk-format.md`, `docs/reference/identifiers.md`, `docs/reference/what-must-never-change.md` |
| `fotela-store`, `Locator`, `BlobStore`, `MetaStore` | `docs/architecture/storage.md` |
| Import order, recovery, failpoints | `docs/architecture/write-order-and-recovery.md` |
| `fotela-index`, rebuild, the changes feed tables | `docs/architecture/index.md` |
| Opening a data directory, locks, leases, NFS, `FOTELA_CACHE` | `docs/architecture/locking.md` |
| `serve`, routes, `/t/` and `/o/`, the viewer | `docs/architecture/serve.md`, `docs/architecture/serve-writes.md` |
| Accounts, sessions, `auth::decide` | `docs/architecture/accounts.md` |
| `--listen`, `--origin`, proxies, device tokens, the `[serve]` table of `config.toml` | `docs/architecture/listening-and-devices.md` |
| Uploads, `104`, resumable bodies | `docs/architecture/uploads.md` |
| `/api/v1`, the changes feed | `docs/architecture/app-interface.md` |
| The page (`web/`) | `docs/architecture/web-page.md` |
| HEIC, DNG, video thumbnails | `docs/architecture/heic.md`, `docs/architecture/dng.md`, `docs/architecture/video.md` |
| Faces: the `fotela-faces` helper, its models and licences, detection in `serve`, the face routes | `docs/architecture/faces.md` |
| Search: the `fotela-search` helper, its packs, the vectors, the worker in `serve`, the search routes | `docs/architecture/search.md` |
| External libraries, `scan` | `docs/architecture/external-libraries.md` |
| Watched folders | `docs/architecture/watched-folders.md` |
| Importing from another photo service: `fotela-sources`, `bring` | `docs/architecture/import-sources.md`; adding a service: `docs/guides/writing-an-import-source.md` |
| Merge, Live Photos | `docs/architecture/merge-and-live-photos.md` |
| Trash and purge | `docs/architecture/trash.md` |
| Backup and restore | `docs/architecture/backup.md` |
| Takeout, time zones, `reextract` | `docs/architecture/takeout-and-time-zones.md`, `docs/architecture/reextract.md` |
| Windows, Linux, case-insensitive file systems | `docs/architecture/platforms.md` |
| `install.sh`, the Docker image, the Mac app's disk image | `docs/guides/installing.md` |
| The Mac app (`apps/mac/`, its own Cargo workspace), `scripts/build-mac-app.sh` | `docs/architecture/mac-app.md` |
| Version numbers: what a release may change, pre-releases, the format and interface versions | `docs/reference/versions.md` |
| Tests: the original strategy (P0) and its harnesses | `docs/guides/testing.md`; the current conventions are under "Test style" below |

## Rules specific to this project

- **Do not change the on-disk format** (design §11): the original naming rule, sidecar v1 fields and byte rules, journal record and segment-header formats, the semantics of existing ops, the sidecar/journal split, or locator opacity. Golden byte-for-byte tests in `fotela-protocol` guard them. A path, once assigned, never changes: a file imported with a wrong date or extension stays there for good, which is why unrecognised RAW and TIFF are skipped rather than guessed.
- **Free to change**: the index schema, the layout of `derived/`, CLI flags, in-memory structures.
- **Users install nothing.** External programs fotela needs ship with it; nothing is downloaded at first run (zero outbound connections by default is a stated promise).
- **Licences**: `deny.toml` is an allow-list of permissive licences. A new licence is the user's decision, not a line to add quietly. LGPL code is never linked into the main binary (plan D16).
- **`serve` writes nineteen things only** (the sixth only with `--empty-trash` or when an administrator asks on the page, and never while a backup folder is set up and its newest backup is not complete; the seventh, eighth, seventeenth and eighteenth only where a backup is set up): the journal, through `Writer` (which calls `Instance::submit_group`, the one path every operation takes; `Instance::submit` is its one-item case); thumbnails, face data and search vectors under `derived/`; imports from configured watched folders and from uploads (a person's, and a guest's through a live collect link under `/c/uploads`, recorded with `asset.guest`), through the writer thread (`Writer::run` → `Instance::watch_import`, `Instance::complete_upload`, and the hourly `Instance::sweep_uploads`) and the same import pipeline, the bodies of uploads being received into the library's staging folder (`originals/<slug>/.staging/u-<id>.upload` and `.json`) until they are imported; and the account document, through `Instance::account_setup|account_create|account_change|account_remove|device_add|device_remove|group_create|group_change|group_remove|library_share|library_leave|shared_seen` inside a `Writer::run` closure; lock state under `.fotela-lock/` (the mode file and the index epoch, with the epoch's twin `db/index_epoch` beside the index; in lease mode its lease record, with `db/lease_epoch` beside the index), and the filesystem probe's own files, removed before the open finishes. No handler touches the index or the journal itself. The write route refuses `asset.purge`, and the collect-link operations (`album.collect`, `album.collect_remove`, `asset.guest`, `asset.release`), which only their own routes record. (Each item was added by the user; another is the user's decision. The device tokens live in the account document rather than being an item of their own. The sixth: daily with `--empty-trash`, and once when an administrator asks with the password again (`POST /api/admin/trash/empty`, `crates/fotela/src/maintenance.rs`), trash 30 days old or more is purged through the writer thread, each run a job of the desk, which removes originals, sidecars and thumbnails, and the run documents under `meta/<slug>/trash/` are written; neither while a backup folder is set up and its newest backup is not known to be complete, nor while its latest attempt failed (`BackupDesk::purge_refusal`). No route purges a chosen asset: the write route refuses `asset.purge`. The seventh and eighth: the backup folder, outside the data directory and through restic only, and `backup.json`. The ninth: `watch.json`, through `Instance::watch_add|watch_change|watch_remove` inside a `Writer::run` closure, from an administrator's `POST /api/admin/watch`, `/watch/change` or `/watch/remove`, each holding the job desk (`console::Jobs::hold`); the watcher then reads it again. The tenth: a new library, its `meta/<slug>/` (and `originals/<slug>/` with its staging folder unless it is external) and its index rows, through `Instance::create_library|create_external_library` inside a `Writer::run_mut` closure, from an administrator's `POST /api/admin/libraries`, holding the job desk; the same closure makes it known to the viewer, the upload desk and the one library list (`App::add_library`); the same library is made when a person joins with an invitation that says so, by `Instance::join` in a `Writer::run_mut` closure holding the job desk. The eleventh: an external library's sidecars, index rows, `.importing` marker and the `tag.add`/`tag.remove` of "original missing", through the stepped scan (`Instance::scan_begin`, then `ScanRun::step` and `ScanRun::finish`, each in a `Writer::run` closure), from an administrator's `POST /api/admin/libraries/{slug}/scan`, a job of the desk; the folder itself is only read, off the writer thread. The twelfth: the `[serve]` table of `config.toml` (`listen`, `origins`, `trust_proxy`, and the share address's `share_listen` and `share_origins`, written only while there is one; the file written whole, its head comment and unknown keys kept), through `Instance::save_serve_settings` inside a `Writer::run` closure, once an administrator's change (`POST /api/admin/listen`, with the password again, holding the job desk while it binds the new address) is kept by `POST /api/admin/listen/confirm` from a page at the new address; a change not kept within two minutes goes back and nothing is saved; a setting given by a flag is not changed. The thirteenth: `meta/system/links.json` (the invitations, reset links and collect links' tokens; a reset link's token only as a hash, an invitation's while it is live, a collect link's until the link is removed), through `Instance::invitation_create|invitation_withdraw|reset_create|reset_use|links_tidy|join|collect_token_put|collect_token_erase` inside a `Writer::run` closure (`join`, which may also make the person's library, inside `Writer::run_mut`), from an administrator's `POST /api/v1/invitations`, `POST /api/v1/invitations/{link_id}/remove` and `POST /api/v1/accounts/{account_id}/reset`, from a person's `POST /api/join` and `POST /api/reset` (the token in the body is the credential), from an album's writer's `POST /api/v1/albums/{album_id}/collect` and `/collect/{link_id}/remove` (the token put before `album.collect` is recorded, erased after `album.collect_remove`), and from the hourly tidy beside the upload sweep. The fourteenth: `meta/system/family.json` (the family's members and the facts between them, written whole), through `Instance::family_member_create|family_member_change|family_member_remove|family_fact_add|family_fact_remove|family_own_member` inside a `Writer::run` closure, from a session's `POST /api/v1/family/members`, `/members/{member_id}`, `/members/{member_id}/remove`, `/relations` and `/me` (what the session may change checked inside the closure against the document as it is then, by `fotela_core::family::may_change_member` and `may_change_fact`), and by `Instance::join` when the invitation carries a relation (the person's member and the fact, in the same `Writer::run_mut` closure); a damaged document stops `serve` from starting. The fifteenth: `db/sessions.json` beside the index (in the cache folder, through `fotela_store::SessionsFile` from `Instance::sessions_file()`): the hashes of browser sessions with their account, last use and a fingerprint of the account's password hash, never a token, written whole by the session table (`crates/fotela/src/session.rs`) at each login, logout and password change, at most once a minute for the last use, and when `serve` is stopped by a signal in lease mode; a cache like the index, not backed up, and a damaged one is read as no sessions. The sixteenth: the models folder `db/models/` in the cache folder, through `fotela_store::SearchFolder` from `Instance::search_folder()`: `settings.json` (the indexing speed, the chosen model and, during a switch, the one serving; a paired remote helper's address, token and fingerprint, the token never answered, printed or logged), written whole through `SearchFolder::replace_settings` inside a `Writer::run` closure from an administrator's `POST /api/admin/search/indexing`, `/model` and `/helper` and by the search worker as a switch goes, keys it does not know kept, a damaged one read as the defaults; and the search packs, installed (downloaded, or from their files) and removed there by the search helper only on an administrator's request, or downloaded by the search worker for an upgrade's new default pack where search is already set up; a cache, not backed up. The seventeenth: a new data directory in an empty or new folder an administrator names, and beside it, when asked, a folder with the files of external libraries, both clear of everything `serve` reads or writes (`FolderRules::check_copy`), through restic and `fotela_core::backup::restore_with` beside the writer thread, from an administrator's `POST /api/backup/copy` with the password again, a job of the desk. The eighteenth: an original or a sidecar of a library of fotela's own that is missing (or an original that is damaged), put back at its own place from a backup with the bytes its sidecar asks for, staged beside the writer thread and put in place inside a `Writer::run` closure, from an administrator's `POST /api/backup/put-back`, a job of the desk, acting only on what the last `POST /api/backup/look` found; a sidecar no backup has is made again from its photo, and when sidecars the index had forgotten come back, `meta/<slug>/.returning` stands meanwhile and the index is built again in place (`Instance::refresh_index`). The nineteenth: what an administrator moves in from another photo service, the files an upload's import writes and journal records with the actor `takeout` or `migrate:<source>`, through `fotela_core::bring::bring` in short `Writer::run` closures, from `POST /api/admin/migrate` with the password again (not for the same source, folder and library as the last run), one run at a time on a thread of its own and no job of the desk (`crates/fotela/src/moving.rs`); the export is only read.)
- **No route outside the table, no decision outside `auth::decide`.** A new route is a new entry in `serve.rs` `table()` with what it needs and who may send it a change (`from`: the page, or the page or a device without a token, or the page or a device on the computer `serve` runs on; only the device login (`POST /api/v1/devices`) and the upload preflight are the second; only the folder dialog (`POST /api/admin/folder-dialog`) is the third; the login's JSON body is part of its defence), and a line in `what_each_route_needs_is_exactly_this` (`crates/fotela/tests/accounts.rs`). A handler never decides for itself who may call it. Nothing printed or answered may contain a password, a hash, a session token or a device token (the one answer that issues a device token excepted).
- **A watched folder is not written to unless it has the delete switch, and then only by `watch/remove.rs`**: a source file is removed only after the library's blob with its hash is read back and matches, and the file is still the one listed (plain path inside the folder, no symbolic link, same size, time and bytes). Directories are never removed. Nothing about a watched folder may become an `Err` inside `Writer::run`: that would stop the writer for good.
- **An external library's folder is never written to**: nothing is created, changed, renamed or removed there, by any command. Tests compare the folder's names, sizes, modification times and bytes before and after.
- **Real photos find bugs synthetic files do not.** The acceptance library at `~/workspace/fotela-acceptance/` is private: never commit it, never copy it out, and do not pull its pictures into the conversation. Check decoding numerically instead (methods in `HANDOFF.md`). The Takeout source on the user's Unraid is read-only and must not be imported wholesale.
- **`crates/fotela/tests/fixtures/plain-v1/` is never regenerated or reformatted.** It is a data directory written once on macOS, checked in byte for byte (`.gitattributes` marks it `-text`), and read by every platform's tests; if a change cannot read it, the change is wrong. A new format feature gets a new folder beside it.
- **SQLite gets its path through `for_sqlite`** (`fotela-index/src/lib.rs`): on Windows SQLite refuses an ordinary path over 260 characters, which the standard library does not. A new place that opens a database file must use it.
- **Test style**: each crate's integration tests are one program: a new file under `tests/` is a `mod` line in that crate's `tests/integration.rs` (`test_programs.rs` fails otherwise). Test names are sentences stating the property. A test for one platform is gated with `cfg`, never skipped at run time. Tests that depend on an external tool report what they actually exercised; a skip must not read as a pass.
- Commit when it makes sense, without asking: a coherent piece of work whose checks pass. On `main`, branch first. Do not push unless asked.

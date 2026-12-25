---
title: Platforms
status: current
last_reviewed: 2026-12-11
applies_to: [crates/fotela/tests/windows.rs, crates/fotela/tests/case.rs, crates/fotela/tests/smoke.rs]
---

# Platforms

## 25. Verification on each platform

The encrypted mode differs by platform: complete on Linux; on macOS for trying out, since photos are on the disk in the clear while they are decoded; refused on Windows ([the encrypted mode](encrypted-mode.md)).

OpenSpec change `windows-and-linux-verification` (2026-11-28). The aim is that problems on a platform are found by tests, and not by the first family member who uses fotela on Windows.

Since 2026-12-11 fotela has no Windows release and none is planned: on Windows it runs in Docker. CI tests Linux (x86_64 and arm64) on every change, and macOS and Windows weekly and when a run is asked for by hand ([CI and releases](../guides/ci-and-releases.md)); every release tests the macOS archive in full. The Windows tests below are kept, so that a Windows build stays possible. This section records which tests were written, what they found, and what is still not verified.

### 25.1 The tests that were added

All are under `crates/fotela/tests/` and drive the real executable.

| File | Where it runs | What it tests |
|---|---|---|
| `smoke.rs` | three platforms; CI runs it once more with a release build | The whole first use: import, `verify --full`, `rebuild` after deleting the index, a page of the timeline and one thumbnail from `serve`. Everything else CI runs is a debug build; this is the only place that reaches a release build |
| `fixture.rs` | three platforms | Copies the data directory in the repository, `fixtures/plain-v1/`, to a temp folder: `verify --full` reports only `no-index`, after `rebuild` the canonical dump equals `fixtures/plain-v1.dump` (both under `crates/fotela/tests/`), `serve` can give the timeline, a thumbnail and an original, and after one more journal record is written it still verifies |
| `case.rs` | Linux only (`#![cfg(target_os = "linux")]`) | Two names in one directory that differ only in case |
| `windows.rs` | one test on three platforms, five on Windows only (`#[cfg(windows)]`) | Long paths, reserved names, names that end in a dot or a space, a file held by another program; the names fotela writes itself |

Tests that are split by platform are always chosen with `cfg` at compile time and never skipped at run time, so there is no "skipped but shown as passed".

**The data directory in the repository** (`crates/fotela/tests/fixtures/plain-v1/`) is a small synthetic library made on macOS with a release build on 2026-11-28: 13 assets (one pair of them a Live Photo), 6 journal records in three segments, only the truth files (`instance.json`, `originals/`, `meta/`), about 21 KB with the dump. `db/` and `derived/` are not in it, so each platform also rebuilds the index once from truth files written by another system. The `.gitattributes` at the repository root marks this directory `-text`: sidecars and journal segments are hashed by bytes and chained, and on Windows one change of line endings at checkout would break them all. **It was made once and is never made again**: its use is to let other systems and later versions read the bytes that this one system and this one version wrote; if one day it cannot be read, the change is wrong, not it. How it was made is recorded in `make_the_fixture` in `fixture.rs`, which does not run by default, and in `fixtures/README.md`.

### 25.2 What was found on Windows

Run on the user's Windows 11 virtual machine (build 26100, the one CI uses, run as SYSTEM through Proxmox's guest agent, using only one directory, `C:\fotela-dev`). This machine cannot compile the Windows code (the C dependencies need Microsoft's assembler), so these tests were compiled and run by hand only on that machine; since then CI compiles and runs them on its Windows runner.

- **One bug, fixed**: when the data directory's path is over 260 characters, `fotela init` failed with `index database: unable to open database file`. The rest of fotela's file operations go through the Rust standard library, which handles long paths itself; SQLite calls Windows directly and is bound by the limit of 260. The fix is in `for_sqlite` in `fotela-index/src/lib.rs`: on Windows it resolves the directory that holds the database file to the `\\?\` form before handing it to SQLite, and on other systems it returns the path as it is. The three places that open and create a database all go through it. The disk format is not involved, and `SCHEMA_VERSION` did not change. After the fix, `init`, creating a library, import, `verify --full`, `rebuild` and `serve` all pass on a data directory more than 300 characters deep.
- **No problem found**: an import source path over 300 characters; names `CON.jpg`, `NUL.jpg`, `aux.png`, and `NUL` with no extension; `a.jpg.` beside `a.jpg`, and `b.jpg ` (ending in a space) beside `b.jpg`. All were imported under their own names with their own contents. The reason is that import resolves the source directory to a canonical path at the very start (`import.rs`), which on Windows gives the `\\?\` form, under which Windows treats every name as it is, and does not remove a trailing dot or treat a reserved name as a device. This is now pinned by a test: if one day the path is no longer canonicalised, `a.jpg.` would be read as `a.jpg` and the test would fail.
- **A file held by another program**: for a source file that another program has open without sharing, import reports `FAILED <path>: cannot be opened: ...(os error 32)` with exit code 1, and the other files are imported as usual; once it is released, importing again fills it in.
- **The names fotela writes itself** (tested on all three platforms): no path segment in the data directory is a reserved name, ends in a dot or a space, contains a character Windows does not allow, or is over 255 UTF-16 units; in the relative path length test it is limited to within 120 characters, which leaves the data directory's own path about 140 characters before it reaches 260. So a library built on Linux or macOS and copied to Windows will have no trouble with names.
- The whole test suite passed on that virtual machine on 2026-11-28 (`FOTELA_TEST_RAW=works`).
- CI now runs macOS, Linux (x86_64) and Windows on GitHub's hosted runners, with `cargo deny` (see [CI and releases](../guides/ci-and-releases.md)); the release build's smoke test passed on all three platforms when it was added (2026-11-28).

### 25.3 Names that differ only in case (Linux)

Import groups source files by "directory + lower-cased stem", in order to pair Live Photos (`IMG_1.heic` with `img_1.MOV`). So `A.JPG` and `a.jpg` fall in the same group. The test found no problem: a group becomes one asset only when it is exactly one picture and one short video, two pictures are still two assets, each with its own name and content; importing again changes nothing. Apart from the journal segment names, every path fotela builds itself is lower case, and no two differ only in case, so a library built on a case-sensitive system can be copied to a case-insensitive one.

One known limit: when a group has three files (`IMG_1.HEIC`, a `img_1.heic` with different content, and `IMG_1.MOV`), the video is paired with neither picture, and three assets result. No content is lost and no name is wrong; one pair is just not made.

On Windows, two names differing only in case were not tested: that situation can be set up only by an administrator turning on case sensitivity for each directory.

### 25.4 The weak guarantee of design §6.2 (write order and crash recovery)

On Windows, "the sidecar is there and the original's directory entry is lost" is about power loss, and there is no way here to cause a power loss, so it remains a **stated limit, not tested behaviour**. The two things it depends on have long had tests on all three platforms: the original is gone and the sidecar is still there, and `verify` reports `missing-blob` (`missing_original` in `fotela-core/tests/verify.rs`, `exit_codes` in `crates/fotela/tests/cli.rs`); importing the same file again fills it back in, with the sidecar unchanged by one byte (`a_missing_or_damaged_original_is_healed_by_importing_it_again` in `fotela-core/tests/import.rs`). No new test was added for it this time.

### 25.5 What is not verified

- Power loss.
- Someone really using it on Windows: this time the tests were run on a virtual machine, and nobody used it to manage photos. On that virtual machine `LongPathsEnabled` is 1 in the registry; fotela's executable has no manifest declaring that it supports long paths, so this switch should by rights have no effect on it (before the fix it did fail), but it was not tried on a machine where it is off.
- On Windows: a data directory on a network share (`\\server\share`); a relative path over 260 characters given to `--data`; the decoding helpers when the data directory is deep (`fotela-raw`, and the HEIC and video decoders, the last two of which have no bundle on Windows anyway).
- **Unraid's file system**: the run on Unraid that was in the plan, the user decided on 2026-11-28 not to do. Running in a container is the same Linux that CI already runs; what really differs is only the file system under the mounted share (the FUSE layer Unraid merges), and whether file locks, renames and SQLite's WAL work normally on it has not been tried. Try it before putting a library on it.
- Locally Linux has only an arm64 container; x86_64 runs only in CI.

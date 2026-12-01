# Proposal

> Design reviewed with the user on 2026-11-28; the decisions are in `design.md`. Briefs follow once this design is approved.

## Why

D3: macOS, Linux and Windows must all work. Windows has only ever run in CI; no test covers long paths, reserved names or names Windows rewrites, and the weak guarantee of design 6.2 ("sidecar present, original's directory entry lost") is unverified there. Linux has been checked on arm64 in a container and x86_64 in CI. Nothing checks that a data directory written on one system is read on another. Plan P1's criterion: all three platforms build and pass a smoke test.

## What Changes

- A smoke test against the built binary on all three platforms: init, create, import, verify, rebuild, one timeline page and one thumbnail from `serve`. CI runs it a second time against the release build.
- A small synthetic data directory, made once on macOS and checked in byte for byte; every platform runs `verify --full` and `serve` on a copy of it.
- Windows-only tests: paths longer than 260 characters in the import source and in the data directory, reserved names (`CON`, `NUL`), names ending in a dot or a space, a source file another program holds locked.
- A Linux-only test: two source files in one folder whose names differ only in case.
- An original lost while its sidecar stayed is already reported by `verify` and restored by importing the same file again, with tests on every platform (nothing new is built for it); design 6.2's weak guarantee on Windows is written down as a limit (it is about power loss, which no test here can produce).
- Bugs the new tests find: a small fix inside fotela's own code goes into this change; anything larger becomes a refusal with a clear message and a documented limit, shown to the user first.

Out of scope:

- A run on the user's Unraid: dropped by the user on 2026-11-28. In a container it is the same Linux CI already runs; what it would have tested is Unraid's file system, which stays untested and is listed so.
- Decoder bundles for Windows and x86_64 (`release-packaging`).
- Power-loss behaviour (cannot be tested in CI; stays listed as unverified).
- A `platform` abstraction crate unless the tests show the need.
- Two names differing only in case on Windows (it needs per-folder case sensitivity switched on by an administrator).

design.md section 11 (the frozen on-disk format): not touched. Originals are named by the rule, so only `original_name` in the sidecar carries the user's name. The checked-in data directory is format v1 as it is today and pins it from outside.

## Capabilities

### New Capabilities

- `platforms`: what fotela guarantees on each operating system it supports.

## Impact

- `crates/fotela/tests/`: `smoke.rs`, `fixture.rs` and `fixtures/plain-v1/`, `case.rs` (Linux), `windows.rs` (Windows).
- `.gitattributes` (new): the fixture is binary, so no checkout rewrites its line endings.
- `.github/workflows/ci.yml`: one more step (the `gh` token here lacks `workflow` scope: pushing it needs ssh).
- Possibly `fotela-core` import or `fotela-store`, if a test finds a bug with a small fix.
- design 6.2, 10, 15; HANDOFF's unverified list.

# Proposal

> Changed 2026-12-01: an archive also holds `fotela-backup/` (restic, `scripts/fetch-restic.sh`, with its licence texts); on macOS the official binary is ad-hoc signed and is signed again with the rest; each archive is tested with `FOTELA_TEST_BACKUP=works`.

> Written 2026-11-26 as part of laying the remaining plan out as changes. Gated on 2026-11-30: plan D21 makes this change the first gate for letting anyone else use the instance (survey §6, cause B4). The criterion is a clean machine from download to a running server in ten minutes, and the release note must say which of D21's three tiers the release is in. Nothing here is approved for implementation: `/team-build release-packaging` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

Plan P7 and HANDOFF's item 7: "users install nothing" is so far only true on the developer's machine. There is no release package; the HEIC and video decoder bundles have been built only on macOS arm64 and Linux arm64, the scripts have no Windows branch, macOS binaries are ad-hoc signed, and risk 4 calls the HEIC build on three platforms the largest uncertainty of packaging.

## What Changes

- A release workflow building, per target (macOS arm64 and x86_64, Linux x86_64 and arm64, Windows x86_64), one archive with `fotela`, `fotela-raw`, `fotela-heif/`, `fotela-video/`, and the licence files each requires (`LICENSE-LGPL-2.1`, `NOTICE`, a third-party licence list).
- Windows branches of `build-heif-bundle.sh` and `build-video-bundle.sh` (or equivalents), and x86_64 builds of both on Linux and macOS.
- The front end is built first (`npm ci --ignore-scripts`, `npm run build` in `web/`) and every `fotela` in an archive is built with `FOTELA_REQUIRE_WEB=1`, so a release without its page cannot be made; the page's tests run with `FOTELA_TEST_WEB=works` (change `web-app-foundation`). The licence notices of what is in the page are inside the executable and linked from the page.
- Each archive is tested as shipped: unpacked on a clean runner with no decoder on `PATH`, `FOTELA_TEST_HEIF=included=works`, `FOTELA_TEST_VIDEO=included=works`, `FOTELA_TEST_RAW=works`.
- macOS: Developer ID signing and notarisation of every executable and library in the archive.
- The bundle dependency check (no library from outside the bundle) on every target; Linux bundles state the C library they need.
- A third-party licence list generated from `cargo deny` / `cargo about` plus the bundled C libraries.

Out of scope:

- Service installers, Homebrew, Scoop, Docker (`service-and-distribution`).
- Auto-update.
- The encrypted-mode feature's packaging (decided in `encrypted-instance`).

design.md section 11 (the frozen on-disk format): not touched.

Needs the user's decision before it is built (standing rules it comes near):

- An Apple Developer ID (a paid account) for signing and notarisation.
- `scripts/build-heif-bundle.sh` is leader-only territory; a Windows toolchain for libheif (MSVC or MinGW) is a choice with licence and runtime consequences.
- Workflow files cannot be pushed with the `gh` token here (no `workflow` scope): ssh only.

## Capabilities

### New Capabilities

- `packaging`: what a downloaded fotela contains, and that it works with nothing else installed.

## Impact

- `.github/workflows/release.yml`.
- `scripts/build-heif-bundle.sh`, `scripts/build-video-bundle.sh`, Windows equivalents.
- Licence list tooling.
- README: install instructions.

---
title: The docs index
status: current
last_reviewed: 2026-12-01
applies_to: [docs/]
---

# The docs index

One line per doc: what it answers. Read this first and open only the docs you need. How to
write and file a doc is in [AUTHORING.md](AUTHORING.md). Code comments cite "design §N":
[design.md](design.md) says which file holds each number.

## Start here

- [plan.md](plan.md): why fotela exists, the decision table D1–D22, the phases P0–P9 and the risks.
- [architecture/overview.md](architecture/overview.md): the truth and the caches, the layers, the assumptions and goals (§0–§2).

## Architecture: how a part works

- [storage.md](architecture/storage.md): the storage layer's interfaces, locators and sidecar keys (§4).
- [write-order-and-recovery.md](architecture/write-order-and-recovery.md): the order an import writes in, and what each crash point leaves (§6).
- [index.md](architecture/index.md): the SQLite index, rebuild, and why live equals rebuilt (§7).
- [locking.md](architecture/locking.md): opening a data directory, flock and leases, the cache folder, NFS and SMB (§29).
- [walkthroughs.md](architecture/walkthroughs.md): three scenarios followed through the system (§13).
- [serve.md](architecture/serve.md): the server, its routes, thumbnails and originals (§16).
- [serve-writes.md](architecture/serve-writes.md): how `serve` writes the journal through the writer thread (§22).
- [accounts.md](architecture/accounts.md): accounts, login, sessions and per-library grants (§27).
- [listening-and-devices.md](architecture/listening-and-devices.md): listening beyond this computer, origins, proxies and device tokens (§28).
- [uploads.md](architecture/uploads.md): the resumable upload API and Live Photo pairs (§30).
- [app-interface.md](architecture/app-interface.md): the version 1 interface and the changes feed (§31).
- [web-page.md](architecture/web-page.md): the static single-page app in `web/` (§32).
- [heic.md](architecture/heic.md): HEIC decoding by a bundled separate program, and colour profiles (§17).
- [dng.md](architecture/dng.md): DNG thumbnails by `fotela-raw`, and its tone curve (§18).
- [video.md](architecture/video.md): video thumbnails by a decode-only ffmpeg (§19).
- [takeout-and-time-zones.md](architecture/takeout-and-time-zones.md): filling metadata from Google Takeout, and fixing time zones (§20).
- [reextract.md](architecture/reextract.md): rewriting sidecars from an older extractor, and picture sizes (§21).
- [merge-and-live-photos.md](architecture/merge-and-live-photos.md): merging a picture and its video into one asset (§23).
- [external-libraries.md](architecture/external-libraries.md): indexing a folder in place without writing to it (§24).
- [platforms.md](architecture/platforms.md): what was verified on Windows, Linux and macOS (§25).
- [watched-folders.md](architecture/watched-folders.md): importing what a sync tool drops into a folder (§26).
- [trash.md](architecture/trash.md): the trash, emptying it, and leftovers (§33).
- [backup.md](architecture/backup.md): backups with restic, pruning and restore (§34).

## Reference: exact formats and values

- [what-must-never-change.md](reference/what-must-never-change.md): what no change may alter after P0 (§11).
- [on-disk-format.md](reference/on-disk-format.md): the plaintext on-disk format: paths, sidecars, the journal (§5).
- [identifiers.md](reference/identifiers.md): asset, library and instance identifiers (§3).
- [encrypted-format.md](reference/encrypted-format.md): the encrypted mode's format, not built yet (Appendix A).
- [commands.md](reference/commands.md): the P0 commands and what each does (§8).
- [dependencies.md](reference/dependencies.md): the crates and programs fotela depends on, and why (§9).
- [app-contract.md](reference/app-contract.md): what a phone app or other outside client may rely on: discovery, device login, uploads, reading, the changes feed, operations, errors, and what is not settled before the first app release.
- [restic-licences.md](reference/restic-licences.md): what is inside the bundled restic, licence by licence.

## Guides: how to do a task

- [running-fotela.md](guides/running-fotela.md): every command, the data-directory variables, building the helpers.
- [testing.md](guides/testing.md): how fotela is tested (§12).
- [ci-and-releases.md](guides/ci-and-releases.md): what CI runs where, and how a release is made and checked.

## Decisions

- [2026-11-25-before-p0.md](decisions/2026-11-25-before-p0.md): the questions settled before P0 started (§14).

## Plans, surveys and reviews

- [2026-11-25-p0.md](plans/2026-11-25-p0.md): P0's state and open items (§15).
- [2026-11-25-later-phases.md](plans/2026-11-25-later-phases.md): an outline of the phases after P0 (§10).
- [2026-11-28-mobile-apps-plan-revision.md](plans/2026-11-28-mobile-apps-plan-revision.md): the reasoning and sources behind adding iOS and Android apps to the plan.
- [2026-11-28-web-app-on-cloudflare-plan.md](plans/2026-11-28-web-app-on-cloudflare-plan.md): a proposed stack and phases for the web app, with a Cloudflare front.
- [2026-11-29-web-app-feature-survey.md](plans/2026-11-29-web-app-feature-survey.md): web features compared with Google Photos, Apple Photos and Immich.
- [2026-11-29-lockless-filesystems.md](plans/2026-11-29-lockless-filesystems.md): the plan for data directories on file systems without reliable locks.
- [2026-11-29-lockless-filesystems-review.md](plans/2026-11-29-lockless-filesystems-review.md): the review of that plan's first draft.
- [2026-11-29-lockless-filesystems-review-v2.md](plans/2026-11-29-lockless-filesystems-review-v2.md): the review of its second draft.
- [2026-11-30-immich-feature-and-release-survey.md](plans/2026-11-30-immich-feature-and-release-survey.md): what Immich users ask for, what fotela must have, and a release plan.
- [2026-11-30-release-workflow-plan.md](plans/2026-11-30-release-workflow-plan.md): how releases are built and checked on GitHub's runners.
- [2026-12-02-android-app-stack-survey.md](plans/2026-12-02-android-app-stack-survey.md): the Android stack to build the app on, what the platform forbids (local network permission, six-hour background cap, 16 KB pages, original-byte access), how the two apps stay alike without sharing UI code, and why both apps live in one repository of their own, `fotela-apps`.
- [2026-12-02-sharing-must-haves.md](plans/2026-12-02-sharing-must-haves.md): what iCloud Shared Albums, Google Photos and Immich each get wrong about sharing, and the six must-haves that follow (plan §3.6, D23).

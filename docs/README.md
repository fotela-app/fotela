---
title: The docs index
status: current
last_reviewed: 2027-01-01
applies_to: [docs/]
---

# The docs index

One line per doc: what it answers. Read this first and open only the docs you need. How to
write and file a doc is in [AUTHORING.md](AUTHORING.md). Code comments cite "design §N":
[design.md](design.md) says which file holds each number.

## Start here

- [architecture/overview.md](architecture/overview.md): the truth and the caches, the layers, the assumptions and goals (§0–§2).

## Architecture: how a part works

- [storage.md](architecture/storage.md): the storage layer's interfaces, locators and sidecar keys (§4).
- [encrypted-mode.md](architecture/encrypted-mode.md): the encrypted store: how it is opened, what differs from the plaintext one, what must not reach the disk or the log, originals in an S3-compatible storage, damage and crashes, what is not built.
- [write-order-and-recovery.md](architecture/write-order-and-recovery.md): the order an import writes in, and what each crash point leaves (§6).
- [index.md](architecture/index.md): the SQLite index, rebuild, and why live equals rebuilt (§7).
- [locking.md](architecture/locking.md): opening a data directory, flock and leases, the cache folder, NFS and SMB (§29).
- [walkthroughs.md](architecture/walkthroughs.md): three scenarios followed through the system (§13).
- [serve.md](architecture/serve.md): the server, its routes, thumbnails and originals (§16).
- [serve-writes.md](architecture/serve-writes.md): how `serve` writes the journal through the writer thread (§22).
- [accounts.md](architecture/accounts.md): accounts, login, sessions, per-library grants, removal and ends, invitations and reset links (§27).
- [family.md](architecture/family.md): the family document (members and facts), who reads and changes what, joining with a relation, and people in photos linked to a member.
- [listening-and-devices.md](architecture/listening-and-devices.md): listening beyond this computer, origins, proxies and device tokens; the saved setting and changing it from the page (§28).
- [collect-links.md](architecture/collect-links.md): a writer's collect link on an album, guests with no account who add files through it, files that wait for a writer, the limits and the security review.
- [uploads.md](architecture/uploads.md): the resumable upload API and Live Photo pairs (§30).
- [app-interface.md](architecture/app-interface.md): the version 1 interface and the changes feed (§31).
- [web-page.md](architecture/web-page.md): the static single-page app in `web/` (§32), with the administrators' console (§32.9).
- [heic.md](architecture/heic.md): HEIC decoding by a bundled separate program, and colour profiles (§17).
- [dng.md](architecture/dng.md): DNG thumbnails by `fotela-raw`, and its tone curve (§18).
- [video.md](architecture/video.md): video thumbnails by a decode-only ffmpeg (§19).
- [faces.md](architecture/faces.md): finding and describing faces with `fotela-faces`, its models and their licences, the check before a model is used, the faces kept under `derived/`, the background worker in `serve`, the face routes and `fotela faces`.
- [search.md](architecture/search.md): finding photos by describing them: the `fotela-search` helper, its packs, their download and their check, the vectors under `derived/`, the background worker and its speeds in `serve`, one helper shared by several households, the search routes and `fotela search`.
- [place-names.md](architecture/place-names.md): where a photo was taken, in words: the border file and the landmark file, their download and how they are made and published, the lookup, the workers in `serve`, the routes and the licence.
- [similar-photos.md](architecture/similar-photos.md): copies and similar shots: the three steps, the rule of capture times, the recommendation, the background thread, what keeping and clearing record, the routes and what it misses.
- [workers.md](architecture/workers.md): photo workers on other computers: which photo `serve` sends and when, what it keeps of what comes back, and what happens while none can be used.
- [fixed-settings.md](architecture/fixed-settings.md): settings that whoever runs a server fixes in `config.toml`, so that an administrator cannot change them, and how the computer is hidden from them.
- [outside-sign-in.md](architecture/outside-sign-in.md): an account tied to an id at an OpenID Connect service, which signs the person in; `[sign_in]` in `config.toml`, what the service has to do, and what stands in for the password asked again.
- [operator-channel.md](architecture/operator-channel.md): the socket on which `serve` answers whoever runs it: what it tells, who may ask, why nothing of a library can be in an answer, and a server that is look only.
- [takeout-and-time-zones.md](architecture/takeout-and-time-zones.md): filling metadata from Google Takeout, and fixing time zones (§20).
- [import-sources.md](architecture/import-sources.md): moving a library in from another photo service: what a source is, how a run goes, what is recorded and what is not (`fotela migrate`, and in `serve` an administrator).
- [reextract.md](architecture/reextract.md): rewriting sidecars from an older extractor, and picture sizes (§21).
- [merge-and-live-photos.md](architecture/merge-and-live-photos.md): merging a picture and its video into one asset (§23).
- [external-libraries.md](architecture/external-libraries.md): indexing a folder in place without writing to it (§24).
- [platforms.md](architecture/platforms.md): what was verified on Windows, Linux and macOS (§25).
- [watched-folders.md](architecture/watched-folders.md): importing what a sync tool drops into a folder (§26).
- [trash.md](architecture/trash.md): the trash, emptying it, and leftovers (§33).
- [backup.md](architecture/backup.md): backups with restic, pruning and restore, also of originals that are in a storage (§34).
- [mac-app.md](architecture/mac-app.md): Fotela.app, which asks where the photos go, runs `fotela serve` from the menu bar and stops it when it quits; its states, its bundle and the six crates allowed for it alone.

## Reference: exact formats and values

- [what-must-never-change.md](reference/what-must-never-change.md): what no change may alter after P0 (§11).
- [on-disk-format.md](reference/on-disk-format.md): the plaintext on-disk format: paths, sidecars, the journal, the account and links documents (§5).
- [identifiers.md](reference/identifiers.md): asset, library and instance identifiers (§3).
- [encrypted-format.md](reference/encrypted-format.md): the encrypted mode's format (Appendix A): a draft: keep no photo only there.
- [commands.md](reference/commands.md): the P0 commands and what each does (§8).
- [dependencies.md](reference/dependencies.md): the crates and programs fotela depends on, and why (§9).
- [app-contract.md](reference/app-contract.md): what a phone app or other outside client may rely on: discovery, device login, uploads, reading, the changes feed, operations, errors, and what is not settled before the first app release.
- [worker-protocol.md](reference/worker-protocol.md): what fotela and a photo worker on another computer say to each other: the messages, the results' bytes, the codes and the limits.
- [versions.md](reference/versions.md): what the release version's three parts promise, before and after 1.0, pre-releases and development builds, and the format and interface versions beside it.
- [restic-licences.md](reference/restic-licences.md): what is inside the bundled restic, licence by licence.

## Guides: how to do a task

- [running-fotela.md](guides/running-fotela.md): every command, the data-directory variables, network shares, building the helpers.
- [testing.md](guides/testing.md): how fotela is tested (§12).
- [ci-and-releases.md](guides/ci-and-releases.md): what CI runs where, and how a release is made and checked.
- [writing-an-import-source.md](guides/writing-an-import-source.md): adding another photo service that people can move in from, step by step.
- [originals-in-a-storage.md](guides/originals-in-a-storage.md): keeping an encrypted library's originals in an S3-compatible storage: the check, turning it on, moving a library or a server, trouble.
- [installing.md](guides/installing.md): installing a release with `install.sh` or the Docker image, upgrading and removing it.
- [unraid.md](guides/unraid.md): fotela as an app on Unraid: which folder, which address, the first password, what goes wrong.
- [beside-immich.md](guides/beside-immich.md): looking at Immich's photos in fotela while Immich goes on running: which folders, read only, and what does not come along.

## Decisions

- [2026-11-25-before-p0.md](decisions/2026-11-25-before-p0.md): the questions settled before P0 started (§14).

## Plans, surveys and reviews

Not in this repository. They are working notes kept on the maintainer's machine, and `.gitignore`
leaves `docs/plans/` out. So is the plan itself (`plan.md`: why fotela exists, the decision table
D1–D24, the phases P0–P9 and the risks): decision and phase numbers cited in these docs refer to
it. The reasoning behind a decision that shipped is in `decisions/`, the specs and the code.

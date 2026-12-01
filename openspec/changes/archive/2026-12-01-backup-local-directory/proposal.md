# Proposal

> Written 2026-11-26; rewritten 2026-12-01 after the discussion with the user and a trial of restic 0.20.0 on synthetic files. The design was approved by the user on 2026-12-01, with the two new things `serve` writes and the rewriting of plan 3.14 and D11.

## Why

There is one copy of the originals and no restore drill. Plan D21 makes the drill a gate for giving fotela to anyone (B3), and `serve --empty-trash` stays off until a backup exists. Plan P6 wants the local folder first.

## What Changes

- A backup is made by **restic**, shipped as a separate program like the decoders (the user's choice over a plain copy and over the `rustic_core` library). It is incremental: what the backup already holds is not read or copied again.
- An administrator sets the backup folder on the page, giving their password again, and presses "Back up now". `fotela backup push` does the same while no server runs.
- `fotela backup set|unset|push|status` (the data directory), `fotela backup list|verify|restore|prune --from <dir>` (the backup folder alone).
- In the backup: every original a sidecar names, `meta/`, `instance.json`, `config.toml`, `watch.json`. Not: `db/`, `derived/`, locks, staging, unfinished uploads, `backup.json`.
- External libraries: metadata only, and an option, off by default, to include their files.
- A password on the backup is optional.
- Backups of the last 30 days are kept; older ones leave only through `backup prune --apply`. As long as an original is missing or damaged without a recorded purge, the last complete backup and every one since stay.
- A restore sets `watch.json` aside, so that a drill imports from and deletes from nothing.

Out of scope:

- Automatic backups, and alerts (`export-restore-and-scrub`).
- S3, sftp and other remotes (`backup-remote-backends`, which becomes much smaller: restic has them).
- Encrypted instances (`encrypted-instance`).
- Stopping a running backup from the page; restoring or pruning from the page.

design.md section 11 (the frozen on-disk format): not touched. `backup.json` is a new instance document. What fotela puts into a restic repository (snapshot trees and tags) must stay readable once shipped, and gets a golden test.

Rules this changes, approved with the design:

- **"`serve` writes six things only" becomes eight**: the backup folder (outside the data directory, through restic), and `backup.json`.
- Plan 3.14 ("a plain copy a file manager can restore from") and D11 are rewritten: a backup is opened with fotela or restic.
- restic is BSD-2-Clause. The licences of the Go modules inside its official binary are listed before it ships; any that is not permissive comes back to the user.

## Capabilities

### New Capabilities

- `backup`: keeping a second copy of the durable set, and getting a working library back from it.

## Impact

- `fotela-store`: what a backup consists of, and running restic (paths stay below this layer).
- `fotela-core`: `backup` module; the cut in a writer job; emptying the trash waits.
- `fotela-protocol`: `backup.json`, tags; golden tests.
- `crates/fotela`: commands, three administrator routes; `web/`: an administrator's screen.
- `scripts/fetch-restic.sh`, CI (`FOTELA_TEST_BACKUP=works`), notices.
